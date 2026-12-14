import {
  commands,
  type CloseAction,
  type CloseInput_Deserialize as CloseInput,
  type Error_Serialize,
} from "$lib/data/bindings";
import { Channel } from "$lib/data/channel";
import { ask } from "./answer";

export type { CloseAction };

/** Posts the draft to the selected Issue or PR, returning its submission timestamp once kept. */
export function postComment(repository: string, number: number, body: string, onChecking: () => void) {
  return withWriteCheck(
    (checking) => commands.postComment({ repository, number, body }, checking),
    onChecking,
  );
}

/** Closes the selected item and passes on any wait to confirm GitHub's answer. */
export function closeItem(input: CloseInput, onChecking: () => void) {
  return withWriteCheck((checking) => commands.closeOnGithub(input, checking), onChecking);
}

function withWriteCheck<T>(
  send: (
    checking: Channel<boolean>,
  ) => Promise<{ status: "ok"; data: T } | { status: "error"; error: Error_Serialize }>,
  onChecking: () => void,
) {
  return ask(() => {
    const checking = new Channel<boolean>();
    checking.onmessage = onChecking;
    return send(checking);
  });
}
