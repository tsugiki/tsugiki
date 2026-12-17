import { cleanup, render, screen } from "@testing-library/svelte";
import { afterEach, expect, it } from "vitest";
import ChangeCounts from "./ChangeCounts.svelte";

afterEach(() => {
  cleanup();
});

it("shows additions and deletions with a readable label for each", () => {
  render(ChangeCounts, { change: { kind: "lines", added: 12, removed: 3 } });

  expect(document.querySelector(".changes")?.textContent).toBe("+12 −3");
  expect(screen.getByLabelText("12 additions").textContent).toBe("+12");
  expect(screen.getByLabelText("12 additions").getAttribute("title")).toBe("12 additions");
  expect(screen.getByLabelText("3 deletions").textContent).toBe("−3");
  expect(screen.getByLabelText("3 deletions").getAttribute("title")).toBe("3 deletions");
});

it("says one addition and one deletion in the singular", () => {
  render(ChangeCounts, { change: { kind: "lines", added: 1, removed: 1 } });

  expect(screen.getByLabelText("1 addition").textContent).toBe("+1");
  expect(screen.getByLabelText("1 deletion").textContent).toBe("−1");
});

it("shows counts in thousands with commas, as their labels do", () => {
  render(ChangeCounts, { change: { kind: "lines", added: 1204, removed: 1000 } });

  expect(document.querySelector(".changes")?.textContent).toBe("+1,204 −1,000");
  expect(screen.getByLabelText("1,204 additions").textContent).toBe("+1,204");
  expect(screen.getByLabelText("1,000 deletions").textContent).toBe("−1,000");
});

it("shows zero counts for a file renamed without content changes", () => {
  render(ChangeCounts, { change: { kind: "lines", added: 0, removed: 0 } });

  expect(document.querySelector(".changes")?.textContent).toBe("+0 −0");
  expect(screen.getByLabelText("0 additions").textContent).toBe("+0");
  expect(screen.getByLabelText("0 deletions").textContent).toBe("−0");
});

it("shows binary for a binary file", () => {
  render(ChangeCounts, { change: { kind: "binary" } });

  expect(document.querySelector(".changes")?.textContent).toBe("binary");
  expect(screen.getByTitle("Binary file").textContent).toBe("binary");
});
