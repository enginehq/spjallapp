// Doing something at a time on the clock.

/** The clock is looked at this often: a timer stands still while the computer sleeps, and one for
 * more than 24 days would go off at once. */
const LOOK = 5_000;

/** When a link that we were let into ends, by this computer's clock. The answer took some time to get
 * here, so the end is counted from the question: a little early is better than late. An older server
 * tells only the time. It has just let us in, so if that seems to be over, this clock is wrong. */
export function ends(
  { asked, left, until }: { asked: number; left?: number; until: number },
  now: number,
): number | undefined {
  if (left !== undefined) return asked + left;
  return now < until ? until : undefined;
}

/** Does it when the clock says `time`, or now if that has passed. Returns how not to. */
export function at(time: number, work: () => void): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const wait = () => {
    const left = time - Date.now();
    if (left <= 0) return work();
    timer = setTimeout(wait, Math.min(left, LOOK));
  };
  wait();
  return () => clearTimeout(timer);
}
