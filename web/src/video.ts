// Moving pictures, ours or somebody else's, and how large they are shown.

import type { Size } from "./wire.ts";

/** Finer than this nobody sees, and phones have finer ones. */
const FINE = 2;

export class Video {
  readonly track: MediaStreamTrack;
  readonly #elements = new Set<HTMLVideoElement>();

  constructor(track: MediaStreamTrack) {
    this.track = track;
  }

  attach(element: HTMLVideoElement): void {
    this.#elements.add(element);
    element.srcObject = new MediaStream([this.track]);
    // Without sound it always may. It fails when another one takes its place at once.
    element.play().catch(() => {});
  }

  detach(element: HTMLVideoElement): void {
    this.#elements.delete(element);
    element.srcObject = null;
  }

  /** How many points of the largest one there are, and none when nobody can see it. */
  size(): Size {
    let [width, height] = [0, 0];
    if (document.visibilityState === "visible") {
      for (const { clientWidth, clientHeight } of this.#elements) {
        [width, height] = [Math.max(width, clientWidth), Math.max(height, clientHeight)];
      }
    }
    const fine = Math.min(devicePixelRatio, FINE);
    return width && height ? [Math.round(width * fine), Math.round(height * fine)] : [0, 0];
  }
}
