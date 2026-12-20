// The draft, save status and Repository state shown by a comment composer, shared by the Conversation
// composer and the new-line composer (#404).
import { commentSize, type CommentSize } from "./comment-size";
import { readOnlyWords, type RepositoryState } from "./repository-state.svelte";
import type { Status, UnsentDraft } from "./unsent-draft.svelte";

/** State a component reads in `$derived` to render one composer. */
export interface ComposerView {
  status: Status;
  readOnlyReason: string | null;
  readOnly: boolean;
  offline: boolean;
  locked: boolean;
  busy: boolean;
  size: CommentSize;
  tooLong: boolean;
  cannotSend: boolean;
  showComposer: boolean;
  showReadOnlyFallback: boolean;
}

export function composerView(
  draft: UnsentDraft,
  repositoryState: RepositoryState | undefined,
  repository: string,
): ComposerView {
  const status = draft.status;
  const readOnlyReason = readOnlyWords(repositoryState, repository);
  const readOnly = readOnlyReason !== null;
  const offline = repositoryState?.connection === "offline";
  const locked = status.kind === "sending" || status.kind === "checking" || status.kind === "uncertain";
  const busy = status.kind === "sending" || status.kind === "checking";
  const size = commentSize(draft.body);
  const tooLong = size.kind === "over";
  const cannotSend = locked || readOnly || offline || tooLong || draft.body.trim() === "";
  const showComposer = !readOnly || draft.body !== "";
  const showReadOnlyFallback = readOnly && !busy;
  return {
    status,
    readOnlyReason,
    readOnly,
    offline,
    locked,
    busy,
    size,
    tooLong,
    cannotSend,
    showComposer,
    showReadOnlyFallback,
  };
}
