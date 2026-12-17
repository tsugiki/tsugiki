// The OS the window runs on. The keys, the key table and the `?` list ask: macOS names Cmd and Option where
// Windows names Ctrl and Alt, and gives the diff's scroll keys Option where Windows gives Ctrl (#1240).

/** The OS the window runs on: "mac" for macOS, "other" for Windows and Linux. */
export type Os = "mac" | "other";

/** The OS `navigator` reports: "mac" for a platform starting with "Mac", else "other". */
export function currentOs(platform: string = navigator.platform): Os {
  return platform.startsWith("Mac") ? "mac" : "other";
}
