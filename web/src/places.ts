// Where the tiles stand, as in the app: crates/ui/src/call.rs.

/** Left, top, width and height. */
export type Place = [number, number, number, number];

export const GAP = 8;
/** The gap between `n` tiles in a row. When there are many and little room, most of it is theirs. */
const gap = (n: number, room: number) => Math.min(GAP, room / (4 * n));

/** `n` equal tiles: as many beside each other as makes them largest. */
export function places(n: number, w: number, h: number): Place[] {
  let best = { across: 1, down: n, tw: 0, th: 0, gx: 0, gy: 0 };
  for (let across = 1; across <= n; across++) {
    const down = Math.ceil(n / across);
    const [gx, gy] = [gap(across, w), gap(down, h)];
    const wide = (w - gx * (across - 1)) / across;
    const high = (h - gy * (down - 1)) / down;
    // Faces fit in anything between a square and a wide picture.
    const tw = Math.min(wide, high * 1.8);
    const th = Math.min(high, wide * 1.2);
    if (tw * th > best.tw * best.th) best = { across, down, tw, th, gx, gy };
  }
  const { across, down, tw, th, gx, gy } = best;
  const top = (h - th * down - gy * (down - 1)) / 2;
  return Array.from({ length: n }, (_, i) => {
    const [x, y] = [i % across, Math.floor(i / across)];
    // The last row may be shorter, and stands in the middle.
    const here = y === down - 1 ? n - across * y : across;
    const left = (w - tw * here - gx * (here - 1)) / 2;
    return [left + x * (tw + gx), top + y * (th + gy), tw, th];
  });
}

/** A shared screen is there to be read: it gets the room, and the `n` others stand beside it. */
export function beside(n: number, w: number, h: number): Place[] {
  if (n === 0) return [[0, 0, w, h]];
  const wide = w > h * 1.3;
  const [big, strip]: [Place, number] = wide
    ? [[0, 0, w * 0.78 - GAP, h], w * 0.22]
    : [[0, 0, w, h * 0.75 - GAP], h * 0.25];
  const long = wide ? h : w;
  const between = gap(n, long);
  const each = Math.min((long - between * (n - 1)) / n, strip * (wide ? 0.75 : 1.4));
  const others = Array.from({ length: n }, (_, i): Place => {
    const along = i * (each + between);
    return wide ? [w - strip, along, strip, each] : [along, h - strip, each, strip];
  });
  return [big, ...others];
}
