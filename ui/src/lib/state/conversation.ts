import { commands } from "$lib/data/bindings";
import { Channel } from "$lib/data/channel";
import { ask } from "./answer";

/** Posts the draft to the selected Issue or PR, keeping an interrupted call's error for the composer. */
export function postComment(repository: string, number: number, body: string, onChecking: () => void) {
  return ask(() => {
    const checking = new Channel<boolean>();
    checking.onmessage = onChecking;
    return commands.postComment({ repository, number, body }, checking);
  });
}
