// A review thread's place, as the Conversation and the rail's Review tab show it.
import type { Subject } from "$lib/state/pr-view.svelte";

/** The thread's file and line, or its file alone, as the Conversation and Review tab name its place. The line
 * is the one it is on, or the one it began on once the code under it changed. */
export function threadPlace(path: string, subject: Subject): string {
  const line = subject.kind === "line" ? (subject.line ?? subject.original) : null;
  return line === null ? path : `${path}:${String(line)}`;
}
