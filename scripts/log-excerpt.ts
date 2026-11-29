// A bounded failure excerpt from a command's log: the first diagnostic with the two lines before it, or the
// log's last lines when it holds none. The bounds keep a failure report short enough to read in a terminal,
// and the full log stays on disk. `crate-test-summary.ts` and `gates.ts` print one.
import { stripVTControlCharacters } from "node:util";

/** The most lines an excerpt holds, and the longest line it prints. */
const MAX_LINES = 12;
const MAX_LINE_LENGTH = 240;

/** One log line as a report prints it: colours stripped, and cut at MAX_LINE_LENGTH with an ellipsis. */
export function preview(raw: string): string {
  const line = stripVTControlCharacters(raw);
  return line.length > MAX_LINE_LENGTH ? `${line.slice(0, MAX_LINE_LENGTH)}…` : line;
}

/** Whether `line` starts a compiler's or tool's error, such as `error:` or `error[E0308]:`. */
export function isErrorLine(line: string): boolean {
  return /^\s*error(?:\[[^\]]+\])?:/.test(line);
}

/**
 * Collects a log's failure excerpt. `isDiagnostic` names a line that starts the useful part, such as the
 * first compiler error. `isPreferred`, when given, names a stronger marker such as a test reporter's `FAIL`;
 * an earlier generic diagnostic then gives way to it, which is the part the reader wants.
 */
export class LogExcerpt {
  private readonly chosen: string[] = [];
  private readonly preferredLines: string[] = [];
  private readonly tail: string[] = [];
  private readonly isDiagnostic: (line: string) => boolean;
  private readonly isPreferred: ((line: string) => boolean) | undefined;

  constructor(isDiagnostic: (line: string) => boolean, isPreferred?: (line: string) => boolean) {
    this.isDiagnostic = isDiagnostic;
    this.isPreferred = isPreferred;
  }

  /** Adds one raw line of the log. */
  add(raw: string): void {
    const line = preview(raw);
    if (this.isPreferred?.(line) === true && this.preferredLines.length === 0) {
      this.preferredLines.push(...this.tail.slice(-2), line);
    } else if (this.preferredLines.length > 0 && this.preferredLines.length < MAX_LINES) {
      this.preferredLines.push(line);
    } else if (this.chosen.length === 0 && this.isDiagnostic(line)) {
      this.chosen.push(...this.tail.slice(-2), line);
    } else if (this.chosen.length > 0 && this.chosen.length < MAX_LINES) {
      this.chosen.push(line);
    }
    this.tail.push(line);
    if (this.tail.length > MAX_LINES) this.tail.shift();
  }

  /** The preferred marker's excerpt, else the diagnostic's, else the log's last 12 lines. */
  get lines(): string[] {
    if (this.preferredLines.length > 0) return this.preferredLines;
    return this.chosen.length > 0 ? this.chosen : this.tail;
  }
}
