import { counted } from "./counted";

/** GitHub's UTF-8 byte limit on a comment or review body (#428, live try 14 of #373). */
export const COMMENT_MAX_BYTES = 262_144;

/** UTF-8 byte count where the counter appears, 10,000 bytes below the limit (#428). */
export const COMMENT_COUNTER_START_BYTES = COMMENT_MAX_BYTES - 10_000;

const LIMIT_TEXT = COMMENT_MAX_BYTES.toLocaleString("en-US");
const utf8 = new TextEncoder();

export type CommentSize =
  | { kind: "under"; bytes: number }
  | { kind: "near"; bytes: number; counter: string }
  | { kind: "over"; bytes: number; counter: string; message: string };

/**
 * Measures the UTF-8 byte length of `body` as sent to GitHub and classifies it for both the counter and
 * submission guard (#428).
 */
export function commentSize(body: string): CommentSize {
  const bytes = utf8.encode(body).byteLength;
  if (bytes < COMMENT_COUNTER_START_BYTES) return { kind: "under", bytes };
  const counter = `${bytes.toLocaleString("en-US")} of ${LIMIT_TEXT} bytes`;
  if (bytes <= COMMENT_MAX_BYTES) return { kind: "near", bytes, counter };
  const over = bytes - COMMENT_MAX_BYTES;
  return {
    kind: "over",
    bytes,
    counter,
    message: `${counter} · ${counted(over, "byte", "bytes")} over GitHub's limit`,
  };
}
