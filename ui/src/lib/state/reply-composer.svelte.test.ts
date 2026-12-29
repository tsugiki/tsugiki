import { describe, expect, it } from "vitest";
import { readyFiles } from "$lib/testing/fixtures";
import { ReplyComposer, type ReplyComposerHost } from "./reply-composer.svelte";
import type { SavedUnsent } from "$lib/data/bindings";

const filled: SavedUnsent = {
  revision: 1,
  state: { kind: "draft", body: "Saved words", not_sent: false },
};
const empty: SavedUnsent = {
  revision: 1,
  state: { kind: "draft", body: "", not_sent: false },
};

/** A reply composer over a diff whose read holds `replies`, or over no diff when it is undefined. */
const replies = (host: Partial<ReplyComposerHost>) =>
  new ReplyComposer({ view: undefined, ...host } as ReplyComposerHost);

describe("ReplyComposer", () => {
  it("opens under a thread only where Reply is offered, and stays where it is open", () => {
    const writable = replies({});
    writable.openReply("T1", true);
    expect(writable.replyThread).toBeUndefined();
    writable.openReply("T1");
    expect(writable.replyThread).toBe("T1");
    writable.openReply("T1");
    expect(writable.replyThread).toBe("T1");
    writable.openReply("T2");
    expect(writable.replyThread).toBe("T2");
    writable.closeReply();
    expect(writable.replyThread).toBeUndefined();
  });

  it("offers Reply in a Read-only Repository for a thread with saved reply text", () => {
    const saved = replies({
      view: readyFiles(0, { unsent_replies: [{ thread: "T1", saved: filled }] }),
    });
    saved.openReply("T1", true);
    expect(saved.replyThread).toBe("T1");

    const blank = replies({
      view: readyFiles(0, { unsent_replies: [{ thread: "T1", saved: empty }] }),
    });
    blank.openReply("T1", true);
    expect(blank.replyThread).toBeUndefined();
  });

  it("keeps a noted reply ahead of an older read, and lets a newer read win", () => {
    const composer = replies({
      view: readyFiles(0, { unsent_replies: [{ thread: "T1", saved: empty }] }),
    });
    composer.noteReplyUnsent("T1", filled);
    expect(composer.unsentReply("T1")).toEqual(filled);
    expect(composer.anyText(readyFiles(0, { unsent_replies: [{ thread: "T1", saved: empty }] }))).toBe(true);

    const newer: SavedUnsent = {
      revision: 2,
      state: { kind: "draft", body: "", not_sent: false },
    };
    const reread = replies({
      view: readyFiles(0, { unsent_replies: [{ thread: "T1", saved: newer }] }),
    });
    reread.noteReplyUnsent("T1", filled);
    expect(reread.unsentReply("T1")).toEqual(newer);
    expect(reread.anyText(readyFiles(0, { unsent_replies: [{ thread: "T1", saved: newer }] }))).toBe(false);
  });
});
