import { describe, expect, it } from "vitest";
import { ItemEditSession, type EditableItem } from "./item-edit-session.svelte";

const editable = (title: string, body: string | null): EditableItem => ({
  title,
  content: body === null ? null : { body, can_edit: true },
});

describe("ItemEditSession", () => {
  it("captures the title and description once, when the edit opens, and forgets them on close", () => {
    const session = new ItemEditSession();

    session.open("title", editable("First title", "First description"));
    expect(session.editing).toBe("title");
    expect(session.titleOriginal).toBe("First title");
    expect(session.bodyOriginal).toBe("First description");

    // Opening the other field keeps what the edit began with.
    session.open("body", editable("Changed title", "Changed description"));
    expect(session.editing).toBe("body");
    expect(session.titleOriginal).toBe("First title");
    expect(session.bodyOriginal).toBe("First description");

    session.close();
    expect(session.editing).toBeUndefined();
    expect(session.titleOriginal).toBeUndefined();
    expect(session.bodyOriginal).toBeUndefined();
  });

  it("opens nothing without a view, and an unread description reads as empty", () => {
    const session = new ItemEditSession();

    session.open("title", undefined);
    session.open("title", null);
    expect(session.editing).toBeUndefined();

    session.open("body", editable("A title", null));
    expect(session.editing).toBe("body");
    expect(session.bodyOriginal).toBe("");
  });

  it("offers the title's Edit when the viewer may edit, or saved text remains on Read-only", () => {
    const session = new ItemEditSession();
    const mayEdit: EditableItem = { title: "T", content: { body: "", can_edit: true } };
    const mayNot: EditableItem = { title: "T", content: { body: "", can_edit: false } };

    expect(session.canEditTitle(mayEdit, false, false)).toBe(true);
    expect(session.canEditTitle(mayEdit, true, false)).toBe(false);
    expect(session.canEditTitle(mayNot, false, true)).toBe(false);
    expect(session.canEditTitle(mayNot, true, true)).toBe(true);
    expect(session.canEditTitle(mayNot, true, false)).toBe(false);
    expect(session.canEditTitle(null, true, true)).toBe(true);
    expect(session.canEditTitle(undefined, false, false)).toBe(false);
    expect(ItemEditSession.readOnly(0)).toBe(false);
    expect(ItemEditSession.readOnly(1)).toBe(true);
  });
});
