import { commands } from "$lib/data/bindings";
import { ask } from "./answer";

/** Posts the draft to the selected Issue or PR, keeping an interrupted call's error for the composer. */
export function postComment(repository: string, number: number, body: string) {
  return ask(() => commands.postComment(repository, number, body));
}
