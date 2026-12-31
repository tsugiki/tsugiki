import { fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { expect, it, vi } from "vitest";
import { updateItem } from "$lib/state/item-write";
import { ok, refused, saved } from "$lib/testing/fixtures";
import ItemEditComposer from "./ItemEditComposer.svelte";

vi.mock("$lib/state/item-write", async (importOriginal) => {
  const actual = await importOriginal<typeof import("$lib/state/item-write")>();
  return { ...actual, updateItem: vi.fn(), saveUnsentText: vi.fn() };
});

const updateItemMock = vi.mocked(updateItem);
const saveUnsent = vi.mocked(
  (await import("$lib/state/item-write"))
    .saveUnsentText as typeof import("$lib/state/item-write").saveUnsentText,
);

const base = {
  repository: "owner/project",
  number: 11,
  kind: "issue" as const,
  currentTitle: "It crashes",
  currentBody: "Old description",
  originalTitle: "It crashes",
  originalBody: "Old description",
  onclose: vi.fn(),
};

it("locks both fields while a save is in flight, so Cancel and Escape do nothing", async () => {
  updateItemMock.mockReset();
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const pending = Promise.withResolvers<ReturnType<typeof ok<string>>>();
  updateItemMock.mockReturnValue(pending.promise);
  const onclose = vi.fn();

  render(ItemEditComposer, { ...base, mode: "title", onclose });
  const form = await screen.findByRole("form", { name: "Edit title" });
  const box = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  await fireEvent.input(box, { target: { value: "A new title" } });
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() => expect(updateItemMock).toHaveBeenCalledOnce());
  const cancel = within(form).getByRole("button", { name: "Cancel" });
  expect(cancel).toHaveProperty("disabled", true);
  // The sibling field locks with the form's own, so nothing typed joins the send late.
  const description = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  expect(description.readOnly).toBe(true);
  await fireEvent.input(description, { target: { value: "Typed during the send" } });
  expect(description.value).toBe("Old description");
  await fireEvent.click(cancel);
  await fireEvent.keyDown(box, { key: "Escape" });
  expect(onclose).not.toHaveBeenCalled();

  pending.resolve(ok("2026-11-04T10:00:00Z"));
  await waitFor(() => expect(onclose).toHaveBeenCalledOnce());
});

it("closes on Cancel, and on Discard clears the other field's text too", async () => {
  updateItemMock.mockReset();
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);

  const onclose = vi.fn();
  const { unmount } = render(ItemEditComposer, { ...base, mode: "title", onclose });
  const form = await screen.findByRole("form", { name: "Edit title" });
  await fireEvent.keyDown(within(form).getByRole("textbox", { name: "Title" }), { key: "Escape" });
  expect(onclose).toHaveBeenCalledOnce();
  unmount();

  onclose.mockReset();
  const noteBody = vi.fn();
  render(ItemEditComposer, {
    ...base,
    mode: "body",
    onclose,
    onunsentBody: noteBody,
    unsentBody: {
      revision: 1,
      state: { kind: "draft", body: "A saved description", not_sent: false },
    },
    repositoryState: { read_only: ["token"], connection: "online" },
  });
  const copy = await screen.findByRole("button", { name: "Copy and open on GitHub" });
  await fireEvent.click(copy);
  const discard = await screen.findByRole("button", { name: "Discard" });
  await fireEvent.click(discard);
  await waitFor(() => expect(onclose).toHaveBeenCalled());
  expect(noteBody).toHaveBeenCalledWith(expect.objectContaining({ revision: 2 }));

  // Escape cancels a body-mode edit through the same keydown.
  updateItemMock.mockReset();
  updateItemMock.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  onclose.mockReset();
  const { unmount: unmountBody } = render(ItemEditComposer, { ...base, mode: "body", onclose });
  const bodyForm = await screen.findByRole("form", { name: "Edit description" });
  await fireEvent.keyDown(within(bodyForm).getByRole("textbox", { name: "Description" }), {
    key: "Escape",
  });
  expect(onclose).toHaveBeenCalledOnce();
  unmountBody();
});

it("rejects typing in the read-only Title beside the description", async () => {
  updateItemMock.mockReset();
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);

  render(ItemEditComposer, {
    ...base,
    mode: "body",
    unsentTitle: {
      revision: 1,
      state: { kind: "draft", body: "Saved title", not_sent: false },
    },
    repositoryState: { read_only: ["token"], connection: "online" },
  });
  const form = await screen.findByRole("form", { name: "Edit description" });
  const title = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  expect(title.value).toBe("Saved title");
  await fireEvent.input(title, { target: { value: "Typed over" } });
  expect(title.value).toBe("Saved title");
});

it("copies the title on a Read-only title edit", async () => {
  updateItemMock.mockReset();
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);

  render(ItemEditComposer, {
    ...base,
    mode: "title",
    unsentTitle: {
      revision: 1,
      state: { kind: "draft", body: "Saved title", not_sent: false },
    },
    repositoryState: { read_only: ["token"], connection: "online" },
  });
  const copy = await screen.findByRole("button", { name: "Copy and open on GitHub" });
  await fireEvent.click(copy);
});

it("sends revision 1 for a field nobody typed in, whose seed was empty", async () => {
  updateItemMock.mockReset();
  updateItemMock.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);

  render(ItemEditComposer, { ...base, mode: "title", currentBody: "", originalBody: "" });
  const form = await screen.findByRole("form", { name: "Edit title" });
  const box = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  await fireEvent.input(box, { target: { value: "A new title" } });
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(updateItemMock).toHaveBeenCalledWith(
      expect.objectContaining({ title_revision: 2, body_revision: 1 }),
      expect.anything(),
    ),
  );
});

it("saves both fields untouched at revision 1", async () => {
  updateItemMock.mockReset();
  updateItemMock.mockResolvedValue(ok("2026-11-04T10:00:00Z"));
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);

  render(ItemEditComposer, { ...base, mode: "title" });
  const form = await screen.findByRole("form", { name: "Edit title" });
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(updateItemMock).toHaveBeenCalledWith(
      expect.objectContaining({ title_revision: 1, body_revision: 1 }),
      expect.anything(),
    ),
  );
});

it("keeps the composer open on a refused save, its untouched title seeded at revision 1 over a saved 0", async () => {
  updateItemMock.mockReset();
  updateItemMock.mockResolvedValue(refused("GitHub refused it"));
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const onclose = vi.fn();

  render(ItemEditComposer, {
    ...base,
    mode: "body",
    currentTitle: "",
    originalTitle: "",
    unsentTitle: {
      revision: 0,
      state: { kind: "draft", body: "A title", not_sent: false },
    },
    onclose,
  });
  const form = await screen.findByRole("form", { name: "Edit description" });
  const box = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "A new description" } });
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(updateItemMock).toHaveBeenCalledWith(
      expect.objectContaining({ title_revision: 1, body_revision: 2 }),
      expect.anything(),
    ),
  );
  expect(onclose).not.toHaveBeenCalled();
  expect(within(form).getByText("GitHub refused it")).toBeTruthy();
});

it("sends nothing on Ctrl+Enter while the title is empty", async () => {
  updateItemMock.mockReset();
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);

  render(ItemEditComposer, { ...base, mode: "title" });
  const form = await screen.findByRole("form", { name: "Edit title" });
  const box = within(form).getByRole("textbox", { name: "Title" }) as HTMLInputElement;
  await fireEvent.input(box, { target: { value: "   " } });
  await fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
  expect(updateItemMock).not.toHaveBeenCalled();
});

it("names a title that changed on GitHub since the edit began, and keeps Save disabled", async () => {
  updateItemMock.mockReset();
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);

  render(ItemEditComposer, {
    ...base,
    mode: "title",
    currentTitle: "Changed on GitHub",
  });
  const form = await screen.findByRole("form", { name: "Edit title" });
  expect(within(form).getByText(/title has changed on GitHub/)).toBeTruthy();
  expect(within(form).getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
  expect(updateItemMock).not.toHaveBeenCalled();
});

it("shows the description's size over the limit in a title edit, and keeps Save disabled", async () => {
  updateItemMock.mockReset();
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);

  render(ItemEditComposer, {
    ...base,
    mode: "title",
    currentBody: "x".repeat(262_145),
    originalBody: "x".repeat(262_145),
  });
  const form = await screen.findByRole("form", { name: "Edit title" });
  const description = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  await fireEvent.input(description, { target: { value: "x".repeat(262_145) } });
  expect(within(form).getByText(/262,145 of 262,144 bytes/)).toBeTruthy();
  expect(within(form).getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
  expect(updateItemMock).not.toHaveBeenCalled();
});

it("does not cancel while the description's check is outstanding", async () => {
  updateItemMock.mockReset();
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);
  const pending = Promise.withResolvers<ReturnType<typeof ok<string>>>();
  updateItemMock.mockReturnValue(pending.promise);
  const onclose = vi.fn();

  render(ItemEditComposer, { ...base, mode: "body", onclose });
  const form = await screen.findByRole("form", { name: "Edit description" });
  const box = within(form).getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement;
  await fireEvent.input(box, { target: { value: "A new description" } });
  await fireEvent.click(within(form).getByRole("button", { name: "Save" }));

  await waitFor(() => expect(updateItemMock).toHaveBeenCalledOnce());
  const cancel = within(form).getByRole("button", { name: "Cancel" });
  expect(cancel).toHaveProperty("disabled", true);
  await fireEvent.click(cancel);
  expect(onclose).not.toHaveBeenCalled();

  pending.resolve(ok("2026-11-04T10:00:00Z"));
  await waitFor(() => expect(onclose).toHaveBeenCalledOnce());
});

it("names a description that changed on GitHub since the edit began, and keeps Save disabled", async () => {
  updateItemMock.mockReset();
  saveUnsent.mockReset();
  saveUnsent.mockResolvedValue(saved);

  render(ItemEditComposer, {
    ...base,
    mode: "title",
    currentBody: "Changed on GitHub",
  });
  const form = await screen.findByRole("form", { name: "Edit title" });
  expect(within(form).getByText(/description has changed on GitHub/)).toBeTruthy();
  expect(within(form).getByRole("button", { name: "Save" })).toHaveProperty("disabled", true);
  expect(updateItemMock).not.toHaveBeenCalled();
});
