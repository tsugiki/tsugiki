// The note a composer and the rail's Review tab show on a closed or merged PR (#404, #413).
import type { PrState } from "$lib/data/bindings";

/** The composer's and Review tab's note on a merged or closed PR, or nothing while it is open. */
export function closedPrNote(state: PrState): string | undefined {
  if (state === "MERGED")
    return "This PR is merged. GitHub still takes comments, though the author may no longer look.";
  if (state === "CLOSED")
    return "This PR is closed. GitHub still takes comments, though the author may no longer look.";
  return undefined;
}
