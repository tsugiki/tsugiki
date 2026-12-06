import { expect, it } from "vitest";
import type { SidebarView } from "$lib/state/workbench.svelte";
import { currentView } from "./sidebar-view";

const mine: SidebarView = { kind: "filter", query: "is:open author:@me" };
const involved: SidebarView = { kind: "filter", query: "is:open involves:@me" };

it.each<[string, SidebarView, SidebarView, "true" | undefined]>([
  ["the Workbench on show", { kind: "whole" }, { kind: "whole" }, "true"],
  ["Action history on show", { kind: "action_history" }, { kind: "action_history" }, "true"],
  ["another view on show", { kind: "review_requests" }, { kind: "whole" }, undefined],
  ["the same Filter on show", mine, { ...mine }, "true"],
  ["another Filter on show", involved, mine, undefined],
  ["a view that isn't a Filter on show", { kind: "whole" }, mine, undefined],
])("marks an entry current for %s", (_, selected, view, current) => {
  expect(currentView(selected, view)).toBe(current);
});
