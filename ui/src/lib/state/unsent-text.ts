// Whether a place's saved state holds Unsent text: text still to send, or one whose send is being checked.
import type { SavedUnsent } from "$lib/data/bindings";

/** Whether `saved` holds Unsent text a Read-only Repository still offers to copy, or the rail keeps open
 * (#413). */
export function hasText(saved: SavedUnsent | null | undefined): boolean {
  if (saved == null) return false;
  return (
    saved.state.kind === "checking" ||
    ((saved.state.kind === "draft" || saved.state.kind === "stranded") && saved.state.body !== "")
  );
}

/** A comment's body with GitHub's line endings and trailing spaces, as the core compares them (#417,
 * #1327), following the shared cases in `testing/markdown-normalization.json`. */
export const normalizedDraft = (text: string) =>
  text
    .replaceAll("\r\n", "\n")
    .replaceAll("\r", "\n")
    .split("\n")
    .map((line) => line.trimEnd())
    .join("\n");

/** Whether `saved` is Unsent text whose lines changed in a newer push, waiting for the user to place it
 * again (#420). */
export function needsPlacement(saved: SavedUnsent | null | undefined): boolean {
  return saved?.state.kind === "stranded";
}

/** The core's words for a send refused because the selected lines changed in a newer push (#420). The
 * stranded composer matches its refusal on them, so a test pins the two copies together. */
export const CHANGED_LINES = "These lines changed in the newer push.";
