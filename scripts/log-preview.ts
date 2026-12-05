export function previewLine(line: string): string {
  return line.length > 240 ? `${line.slice(0, 240)}…` : line;
}

export function keepLogTail(tail: string[], line: string): void {
  tail.push(previewLine(line));
  if (tail.length > 12) tail.shift();
}
