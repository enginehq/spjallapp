// Whose sound and pictures cannot be read with this link. A moment's trouble does not count, and
// whoever can be read again is not hidden any longer.

/** After so many seconds in which nothing of theirs could be read it is the wrong key. */
const WRONG = 3;

export class Locks {
  /** For how many such seconds, for each person. */
  readonly #wrong = new Map<string, number>();

  /** Something of theirs came within the last second, and any of it could be read or not. */
  came(who: string, read: boolean): void {
    if (read) this.#wrong.delete(who);
    else this.#wrong.set(who, (this.#wrong.get(who) ?? 0) + 1);
  }

  forget(who: string): void {
    this.#wrong.delete(who);
  }

  has(who: string): boolean {
    return (this.#wrong.get(who) ?? 0) >= WRONG;
  }
}
