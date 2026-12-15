// Symbol occurrence highlights for the picked word in the diff, file view and Definition peek (#839).
import { commands, type DefinitionLookup, type SymbolOccurrence } from "$lib/data/bindings";
import type { Occurrence } from "./pick";

/** Monotonic ticket across every code surface, so no two highlight requests share a cancel ticket. */
let lastTicket = 0;
const nextTicket = () => (lastTicket += 1);

/** Groups `occurrences` by 1-based line number for lookup while drawing rows. */
export function groupOccurrences(
  occurrences: readonly SymbolOccurrence[],
): ReadonlyMap<number, readonly Occurrence[]> {
  // Built anew for each answer, so it needn't be reactive itself.
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  const byLine = new Map<number, Occurrence[]>();
  for (const { line, start, end } of occurrences) {
    if (start >= end) continue;
    const ranges = byLine.get(line) ?? [];
    ranges.push({ start, end });
    byLine.set(line, ranges);
  }
  return byLine;
}

/** Tracks one surface's symbol-occurrence highlight requests, cancelling superseded asks and dropping
 * stale replies. `M` carries the document/revision metadata the surface matches rows against. */
export class HighlightState<M> {
  current = $state.raw<{ meta: M; byLine: ReadonlyMap<number, readonly Occurrence[]> }>();
  #active = 0;
  #pending: number | undefined;

  /** Clears old occurrences and cancels any in-flight highlight request. */
  clear() {
    if (this.#pending !== undefined) {
      const ticket = this.#pending;
      this.#pending = undefined;
      void commands.cancelHighlights(ticket);
    }
    this.#active = nextTicket();
    this.current = undefined;
  }

  /** Clears old occurrences, cancels any in-flight request, and asks the core for occurrences of the
   * picked symbol. Replies are discarded if superseded or if `stillValid()` is false when they arrive. */
  async ask(lookup: Omit<DefinitionLookup, "ticket">, meta: M, stillValid: () => boolean) {
    this.clear();
    const ticket = this.#active;
    this.#pending = ticket;
    const answer = await Promise.resolve(commands.documentHighlights({ ...lookup, ticket })).catch(
      () => undefined,
    );
    if (this.#pending === ticket) this.#pending = undefined;
    if (ticket !== this.#active || !stillValid()) return;
    if (answer?.status !== "ok" || answer.data.length === 0) return;
    const byLine = groupOccurrences(answer.data);
    if (byLine.size > 0) this.current = { meta, byLine };
  }
}
