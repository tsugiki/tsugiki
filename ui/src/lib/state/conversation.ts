import { Channel } from "@tauri-apps/api/core";
import { commands } from "$lib/data/bindings";
import { ask } from "./answer";

/** Posts the draft to the selected Issue or PR, keeping an interrupted call's error for the composer. */
export function postComment(repository: string, number: number, body: string, onChecking: () => void) {
  return ask(() => {
    const checking = new Channel<boolean>();
    checking.onmessage = onChecking;
    return commands.postComment({ repository, number, body }, checking);
  });
}
