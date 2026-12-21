// A review thread's place, as the Conversation and the rail's Review tab show it.
import type { Subject } from "$lib/state/pr-view.svelte";
import { rangeWords } from "./line-range";

/** The thread's file and line or range, or its file alone, as the Conversation and Review tab name its
 * place. The line is the one it is on, or the one it began on once the code under it changed. */
export function threadPlace(path: string, subject: Subject): string {
  if (subject.kind !== "line") return path;
  const line = subject.line ?? subject.original;
  if (line === null) return path;
  if (subject.start) return `${path}:${rangeWords(subject.start, { side: subject.side, line })}`;
  return `${path}:${String(line)}`;
}
