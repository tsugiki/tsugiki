import { stripVTControlCharacters } from "node:util";

export const excerptLines = 12;

export function previewLine(line: string): string {
  return line.length > 240 ? `${line.slice(0, 240)}…` : line;
}

export class LogTail {
  readonly lines: string[] = [];

  add(line: string) {
    this.lines.push(previewLine(line));
    if (this.lines.length > excerptLines) this.lines.shift();
  }
}

export async function* plainLines(lines: Iterable<string> | AsyncIterable<string>) {
  for await (const line of lines) yield stripVTControlCharacters(line);
}
