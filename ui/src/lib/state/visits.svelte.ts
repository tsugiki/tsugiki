/** The places the user has been, in order, which `Alt+←` and `Alt+→`, the arrows over the Detail pane and
 * the mouse's back and forward buttons go through (#186, #586). */
export class Visits<T> {
  readonly #same: (one: T, other: T) => boolean;
  readonly #recency: { key: (place: T) => PropertyKey; limit: number } | undefined;
  #recent = $state.raw<T[]>([]);
  /** Raw, so each place comes back as it went in, and `same` can compare places by what they hold. */
  #places = $state.raw<T[]>([]);
  /** Where among the places the user is, or -1 before the first visit. */
  #at = $state(-1);

  /** Visits that `same` says name one place count once, when they come one after the other. */
  constructor(
    same: (one: T, other: T) => boolean,
    recency?: { key: (place: T) => PropertyKey; limit: number },
  ) {
    this.#same = same;
    this.#recency = recency;
  }

  /** The place on show, or undefined before the first visit. */
  get current(): T | undefined {
    return this.#places[this.#at];
  }

  /** Updates the current visit in place without adding a stop or clearing Forward (#1236). */
  replaceCurrent(place: T): void {
    if (this.#at < 0) return;
    this.#places = [...this.#places.slice(0, this.#at), place, ...this.#places.slice(this.#at + 1)];
  }

  /** Goes to `place`, dropping the places ahead of a new visit, and returns the entry on show. */
  visit(place: T): T {
    const here = this.#places[this.#at];
    if (here !== undefined && this.#same(here, place)) return here;
    this.#places = [...this.#places.slice(0, this.#at + 1), place];
    this.#at += 1;
    this.#remember(place);
    return place;
  }

  /** The place before, if there is one, which the user is now at. */
  back(): T | undefined {
    return this.go(-1);
  }

  /** The place ahead, if there is one, which the user is now at. */
  forward(): T | undefined {
    return this.go(1);
  }

  /** The place `steps` away, back for a negative number, if there is one, which the user is now at. */
  go(steps: number): T | undefined {
    const place = this.#places[this.#at + steps];
    if (place !== undefined) {
      this.#at += steps;
      this.#remember(place);
    }
    return place;
  }

  /** The most recently opened items, including those whose Forward entries were cleared. */
  recent(): readonly T[] {
    return this.#recent;
  }

  #remember(place: T): void {
    const recency = this.#recency;
    if (recency === undefined) return;
    const key = recency.key(place);
    const others = this.#recent.filter((other) => recency.key(other) !== key);
    this.#recent = [place, ...others].slice(0, recency.limit);
  }

  /** Up to `limit` places before this one, the nearest first. */
  behind(limit: number): T[] {
    return this.#places.slice(Math.max(0, this.#at - limit), Math.max(0, this.#at)).reverse();
  }

  /** Up to `limit` places ahead of this one, the nearest first. */
  ahead(limit: number): T[] {
    return this.#places.slice(this.#at + 1, this.#at + 1 + limit);
  }
}
