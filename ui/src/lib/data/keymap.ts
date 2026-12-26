// Generated from tsugiki-core's key table by `npm run bindings`. Do not edit.

/** Each action the user can bind, with its title, default key and where it works. */
export const KEYMAP = [
  {
    "action": "command_palette",
    "title": "Command Palette",
    "key": "ctrl+shift+p",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "quick_open",
    "title": "Quick Open",
    "key": "ctrl+p",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "go_to_definition",
    "title": "Go to Definition",
    "key": "f12",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "peek_definition",
    "title": "Peek Definition",
    "key": "alt+f12",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "next_change",
    "title": "Next Change",
    "key": "f7",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "previous_change",
    "title": "Previous Change",
    "key": "shift+f7",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "next_thread",
    "title": "Next Comment Thread",
    "key": "f8",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "previous_thread",
    "title": "Previous Comment Thread",
    "key": "shift+f8",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "find_in_diff",
    "title": "Find in Diff",
    "key": "ctrl+f",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "toggle_sidebar",
    "title": "Hide or Show the Sidebar",
    "key": "ctrl+b",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "toggle_issue_list",
    "title": "Hide or Show the Issue List",
    "key": "ctrl+alt+b",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "next_pane",
    "title": "Next Pane",
    "key": "f6",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "previous_pane",
    "title": "Previous Pane",
    "key": "shift+f6",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "unfold",
    "title": "Unfold an Issue's PRs",
    "key": "arrowright",
    "mac_key": null,
    "context": "issue_list"
  },
  {
    "action": "fold",
    "title": "Fold an Issue's PRs",
    "key": "arrowleft",
    "mac_key": null,
    "context": "issue_list"
  },
  {
    "action": "toggle_detail_only",
    "title": "Show Only the Detail Pane, or the Panes",
    "key": "ctrl+k z",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "toggle_diff_view",
    "title": "Unified or Side by Side",
    "key": "ctrl+alt+u",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "toggle_files_mode",
    "title": "All Files or One File at a Time",
    "key": "ctrl+k o",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "unfold_unchanged",
    "title": "Unfold Unchanged Files",
    "key": "ctrl+k j",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "toggle_viewed",
    "title": "Toggle Viewed",
    "key": "ctrl+k v",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "toggle_rail_files",
    "title": "Files in the Rail",
    "key": "ctrl+k f",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "toggle_rail_review",
    "title": "Review in the Rail",
    "key": "ctrl+k w",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "search_in_rail",
    "title": "Search in the Rail",
    "key": "ctrl+shift+f",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "next_tab",
    "title": "Next Tab",
    "key": "ctrl+pagedown",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "previous_tab",
    "title": "Previous Tab",
    "key": "ctrl+pageup",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "next_file",
    "title": "Next File",
    "key": "alt+pagedown",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "previous_file",
    "title": "Previous File",
    "key": "alt+pageup",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "scroll_diff_up",
    "title": "Scroll diff up",
    "key": "ctrl+arrowup",
    "mac_key": "alt+arrowup",
    "context": "diff"
  },
  {
    "action": "scroll_diff_down",
    "title": "Scroll diff down",
    "key": "ctrl+arrowdown",
    "mac_key": "alt+arrowdown",
    "context": "diff"
  },
  {
    "action": "send_comment",
    "title": "Send Comment",
    "key": "ctrl+enter",
    "mac_key": null,
    "context": "composer"
  },
  {
    "action": "send_comment_now",
    "title": "Send Comment Now",
    "key": "ctrl+shift+enter",
    "mac_key": null,
    "context": "composer"
  },
  {
    "action": "open_in_editor",
    "title": "Open in Editor",
    "key": "ctrl+shift+e",
    "mac_key": null,
    "context": "diff"
  },
  {
    "action": "local_mark",
    "title": "Local Mark",
    "key": "ctrl+k m",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "pin",
    "title": "Pin or Unpin",
    "key": "ctrl+k p",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "pick_theme",
    "title": "Pick a Theme",
    "key": "ctrl+k t",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "reload_themes",
    "title": "Reload Themes",
    "key": "ctrl+k r",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "go_back",
    "title": "Go Back",
    "key": "alt+arrowleft",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "go_forward",
    "title": "Go Forward",
    "key": "alt+arrowright",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "open_on_github",
    "title": "Open on GitHub",
    "key": "ctrl+shift+g",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "switch_repository",
    "title": "Switch Repository",
    "key": "ctrl+r",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "go_home",
    "title": "Go to Home",
    "key": null,
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "reset_layout",
    "title": "Reset Layout",
    "key": null,
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "archive",
    "title": "Archive",
    "key": "e",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "mute",
    "title": "Mute",
    "key": "m",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "mute_author",
    "title": "Mute Author",
    "key": null,
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "undo",
    "title": "Undo",
    "key": "ctrl+z",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "mark_seen",
    "title": "Mark Seen",
    "key": "q",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "mark_unseen",
    "title": "Mark Unseen",
    "key": "shift+q",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "open_settings",
    "title": "Open Settings",
    "key": "ctrl+,",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "zoom_in",
    "title": "Zoom In",
    "key": "ctrl+=",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "zoom_out",
    "title": "Zoom Out",
    "key": "ctrl+-",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "zoom_reset",
    "title": "Reset Zoom",
    "key": "ctrl+0",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "toggle_hud",
    "title": "Show or Hide the Performance HUD",
    "key": "ctrl+shift+h",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "open_devtools",
    "title": "Open DevTools",
    "key": "ctrl+shift+i",
    "mac_key": null,
    "context": "anywhere"
  },
  {
    "action": "show_keys",
    "title": "List the View's Keys",
    "key": "?",
    "mac_key": null,
    "context": "anywhere"
  }
] as const;

/** What Shift makes each key type on a US keyboard, by what the key types alone. */
export const SHIFTED: Readonly<Record<string, string>> = {
  "'": "\"",
  ",": "<",
  "-": "_",
  ".": ">",
  "/": "?",
  "0": ")",
  "1": "!",
  "2": "@",
  "3": "#",
  "4": "$",
  "5": "%",
  "6": "^",
  "7": "&",
  "8": "*",
  "9": "(",
  ";": ":",
  "=": "+",
  "[": "{",
  "\\": "|",
  "]": "}",
  "`": "~"
};
