import {
  commands,
  type CloseAction,
  type CloseInput_Deserialize as CloseInput,
  type Error_Serialize,
  type SavedUnsent,
  type UnsentKey_Deserialize as UnsentKey,
  type UnsentRevision,
  type UnsentState,
} from "$lib/data/bindings";
import { Channel } from "$lib/data/channel";
import { ask } from "./answer";

export type { CloseAction, SavedUnsent, UnsentKey, UnsentRevision, UnsentState };

/** Saves or clears a composer's Unsent text straight on the Store thread (#394). */
export function saveUnsentText(key: UnsentKey, body: string | null, revision: UnsentRevision) {
  return ask(() => commands.saveUnsentText(key, body, revision));
}

/** Posts the draft to the selected Issue or PR, returning its submission timestamp once kept and keeping an
 * interrupted call's error for the composer. */
export function postComment(
  repository: string,
  number: number,
  body: string,
  revision: UnsentRevision,
  onChecking: () => void,
) {
  return withWriteCheck(
    (checking) => commands.postComment({ repository, number, body, revision }, checking),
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
