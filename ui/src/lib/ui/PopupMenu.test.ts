import { fireEvent, render, screen } from "@testing-library/svelte";
import { expect, it, vi } from "vitest";
import PopupMenu from "./PopupMenu.svelte";

it("keeps focus in the menu when every entry is off", () => {
  render(PopupMenu, {
    label: "Actions",
    entries: [{ label: "Archive", run: undefined }],
    x: 0,
    y: 0,
    onclose: vi.fn(),
  });
  expect(document.activeElement).toBe(screen.getByRole("menu"));
});

it("blocks a repeated Enter and a right-click inside the menu, and dismisses on Tab", async () => {
  const run = vi.fn();
  const onclose = vi.fn();
  render(PopupMenu, { label: "Actions", entries: [{ label: "Archive", run }], x: 0, y: 0, onclose });
  const archive = screen.getByRole("menuitem", { name: "Archive" });

  await fireEvent.keyDown(archive, { key: "Enter", repeat: true });
  expect(await fireEvent.contextMenu(archive)).toBe(false);
  await fireEvent.pointerCancel(document.body);
  expect(run).not.toHaveBeenCalled();
  expect(onclose).not.toHaveBeenCalled();

  await fireEvent.keyDown(archive, { key: "Tab" });
  expect(onclose).toHaveBeenCalledExactlyOnceWith("return-focus");
});
