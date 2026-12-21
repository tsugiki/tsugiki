// Whether a place's saved state holds Unsent text: text still to send, or one whose send is being checked.
import type { SavedUnsent } from "$lib/data/bindings";

/** Whether `saved` holds Unsent text a Read-only Repository still offers to copy, or the rail keeps open
 * (#413). */
export function hasText(saved: SavedUnsent | null | undefined): boolean {
  if (saved == null) return false;
  return saved.state.kind === "checking" || (saved.state.kind === "draft" && saved.state.body !== "");
}
