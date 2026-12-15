// Sends pages to the system browser. Tsugiki never navigates its own window to a web page
// (docs/devel/links.md).
import { commands, type GitHubItem } from "$lib/data/bindings";
import { problemIn } from "./answer";

export type { GitHubItem };

/** Opens an Issue or a PR on GitHub, and says what went wrong if it couldn't. */
export const openOnGitHub = (repository: string, item: GitHubItem) =>
  problemIn(commands.openOnGithub(repository, item));

/** Opens a link from a description or a comment, and says what went wrong if it couldn't. */
export const openLink = (address: string) => problemIn(commands.openLink(address));

const COPY_FAILED = "Tsugiki couldn't copy the comment to the clipboard.";

/** Copies `text` to the system clipboard, and says what went wrong if it couldn't. */
export async function copyText(text: string): Promise<string | undefined> {
  if (typeof navigator === "undefined" || !navigator.clipboard?.writeText) return COPY_FAILED;
  try {
    await navigator.clipboard.writeText(text);
    return undefined;
  } catch {
    return COPY_FAILED;
  }
}
