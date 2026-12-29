// Whose sound and pictures cannot be read with this link. A moment's trouble does not count, and
// whoever can be read again is not hidden any longer.

/** After so many mistakes within so many milliseconds it is the wrong key. LiveKit's worker tells
 * of one each second, and of a few in a row. */
const WRONG = 3;
const WITHIN = 10_000;

export class Locks {
  /** When it went wrong lately, for each person. */
  readonly #wrong = new Map<string, number[]>();
  /** Who is locked, and how much of theirs had come out when that was last looked at. */
  readonly #locked = new Map<string, number | undefined>();

  /** Something of theirs could not be read. */
  failed(who: string, now: number): void {
    const lately = [...(this.#wrong.get(who) ?? []).filter((at) => now - at < WITHIN), now];
    this.#wrong.set(who, lately);
    if (lately.length >= WRONG && !this.#locked.has(who)) this.#locked.set(who, undefined);
  }

  /** `came` is how much of theirs has come out in all: pictures, and seconds of sound. Only what
   * could be read comes out, so more of it since the last look opens the lock. */
  looked(who: string, came: number): void {
    if (!this.#locked.has(who)) return;
    const before = this.#locked.get(who);
    if (before !== undefined && came - before > 0.5) this.forget(who);
    else this.#locked.set(who, came);
  }

  forget(who: string): void {
    this.#wrong.delete(who);
    this.#locked.delete(who);
  }

  has(who: string): boolean {
    return this.#locked.has(who);
  }

  all(): string[] {
    return [...this.#locked.keys()];
  }
}
