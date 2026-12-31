// A key for a new review thread's target, the same whichever fields its shape leaves out.
import type { NewThreadTarget_Serialize as NewThreadTarget } from "$lib/data/bindings";

/** A key for new review thread `target`, the same whichever fields its shape leaves out. */
export function newThreadKey(target: NewThreadTarget): string {
  return target.kind === "file"
    ? JSON.stringify(["file", target.path])
    : JSON.stringify([
        "line",
        target.path,
        target.side,
        target.line,
        target.start?.side ?? null,
        target.start?.line ?? null,
        target.head,
      ]);
}
