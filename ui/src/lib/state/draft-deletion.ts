// Capture the original place before Delete removes the thread from Files.
import { commands } from "$lib/data/bindings";
import { ask } from "./answer";
import { postReviewThread, replyToReviewThread } from "./item-write";
import type { DiffThread, PrFilesState } from "./pr-files.svelte";

export function draftPlace(
  diff: Pick<PrFilesState, "view" | "number" | "repository">,
  thread: DiffThread,
  index: number,
  draft: string,
) {
  const { repository, number } = diff;
  if (index > 0)
    return { key: { kind: "reply", repository, number, thread: thread.id } as const, placed: true };
  const origin = thread.draft_subject;
  if (origin && diff.view?.state === "ready") {
    const [path, subject] = origin;
    if (subject.kind === "file") {
      return {
        key: { kind: "new_thread", repository, number, target: { kind: "file", path } } as const,
        placed: true,
      };
    }
    const line = subject.line ?? subject.original;
    if (line !== null) {
      const target = {
        kind: "line",
        path,
        line,
        side: subject.side,
        start: subject.start,
        head: diff.view.head,
      } as const;
      const placed =
        subject.line !== null &&
        thread.at.kind !== "outdated" &&
        thread.at.kind !== "gone" &&
        !thread.line_check;
      return { key: { kind: "new_thread", repository, number, target } as const, placed };
    }
  }
  return { key: { kind: "draft_edit", repository, draft } as const, placed: false };
}

/** Keep the body at its original place before either the placement check or the Pending-only reply. */
export async function restoreDraft(
  { key, placed }: ReturnType<typeof draftPlace>,
  body: string,
): Promise<string | undefined> {
  const saved = await ask(() => commands.restoreDraftText(key, body));
  if (saved.status === "error") return saved.error.message;
  if (!placed || key.kind === "draft_edit")
    return "The original anchor could not be checked. Your text is kept.";
  const revision = saved.data;
  const checking = () => undefined;
  const input = { repository: key.repository, number: key.number, body, revision };
  const result =
    key.kind === "reply"
      ? await replyToReviewThread({ ...input, thread: key.thread }, checking)
      : await postReviewThread({ ...input, target: key.target }, checking);
  return result.status === "error" ? result.error.message : undefined;
}
