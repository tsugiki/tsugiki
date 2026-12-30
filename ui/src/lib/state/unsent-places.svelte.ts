// The saved Unsent states composers hand over before a read brings them back, against the read's own
// states: a newer read wins over a composer's note, and a note at the same revision wins over the read.
import { SvelteMap, SvelteSet } from "svelte/reactivity";
import type { SavedUnsent } from "$lib/data/bindings";
import { hasText } from "./unsent-text";

/** The saved states of one composer kind's places, keyed by place. */
export class UnsentPlaces {
  readonly #saved = new SvelteMap<string, SavedUnsent>();

  /** The saved state of `key`, as the read last gave it or a composer last saved it. A newer read wins
   * over what a composer saved before it; at the same revision the composer's note wins. */
  at(key: string, remote: SavedUnsent | undefined): SavedUnsent | undefined {
    const local = this.#saved.get(key);
    if (local === undefined) return remote;
    if (remote === undefined || local.revision >= remote.revision) return local;
    return remote;
  }

  /** Keeps the saved state a composer handed over before a read brings it back in the view, and
   * returns whether it stored the note. A note older than `held` — the merged state the caller's
   * reader answers with — is dropped, so a stale composer cannot overwrite newer text where no
   * remote entry outranks it in `at` (#1372). Equal revisions land. */
  note(key: string, saved: SavedUnsent, held: SavedUnsent | undefined): boolean {
    if (held !== undefined && saved.revision < held.revision) return false;
    this.#saved.set(key, saved);
    return true;
  }

  /** Keeps `saved` at `key` whatever `note` would hold. For an answer the Store itself gave —
   * a confirmed move's tombstone at its source and its moved text at the destination — which
   * outranks a note a composer handed over during the move's flight (#1384, #1401). Never for a
   * composer's own handover: `note` is that. */
  set(key: string, saved: SavedUnsent): void {
    this.#saved.set(key, saved);
  }

  /** The places a composer has handed a saved state over for, by key. */
  keys(): string[] {
    return [...this.#saved.keys()];
  }

  /** Whether any of `keys` holds Unsent text, as `hasText` judges each place's saved state. */
  anyText(keys: readonly string[], read: (key: string) => SavedUnsent | undefined): boolean {
    return keys.some((key) => hasText(this.at(key, read(key))));
  }

  /** The keys `remoteKeys` and the noted keys together, each once. */
  allKeys(remoteKeys: readonly string[]): string[] {
    const keys = new SvelteSet<string>(remoteKeys);
    for (const key of this.#saved.keys()) keys.add(key);
    return [...keys];
  }
}
