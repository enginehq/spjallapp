// The page's side of what encrypts: see worker.ts.

import type { FromWorker, Line, Streams, ToWorker } from "./worker.ts";

type End = RTCRtpSender | RTCRtpReceiver;
/** The older way to the frames, which only Chrome and its like have. */
type Old = End & { createEncodedStreams(): Streams };

const isOld = () => "createEncodedStreams" in RTCRtpSender.prototype;

/** Whether this browser can encrypt at all. */
export const canSeal = () =>
  typeof RTCPeerConnection !== "undefined" && (isOld() || typeof RTCRtpScriptTransform !== "undefined");

/** What a connection has to be started with, so that no frame goes around it. */
export const sealable = () =>
  (isOld() ? { encodedInsertableStreams: true } : {}) as Partial<RTCConfiguration>;

/** How long the worker may take to begin. */
const BEGIN = 10_000;

export class Sealer {
  /** Nothing is encrypted any more, so nothing is sent either. */
  onbroken: () => void = () => {};
  /** Something came of somebody within the last second, and any of it could be read or not. */
  oncame: (who: string, read: boolean) => void = () => {};
  readonly ready: Promise<void>;
  readonly #worker = new Worker("/call/page/worker.js", { type: "module" });
  #lines = 0;

  constructor() {
    this.ready = new Promise((resolve, reject) => {
      const broken = () => {
        reject(new Error("the worker does not run"));
        this.onbroken();
      };
      this.#worker.addEventListener("error", broken);
      this.#worker.addEventListener("messageerror", broken);
      this.#worker.addEventListener("message", ({ data }: MessageEvent<FromWorker>) => {
        if (data.say === "ready") resolve();
        else if (data.say === "came") this.oncame(data.who, data.read);
        else broken();
      });
      setTimeout(() => reject(new Error("the worker does not begin")), BEGIN);
    });
    // Whoever joins waits for it, and later nobody does.
    this.ready.catch(() => {});
  }

  #say(said: ToWorker, hand: Transferable[] = []): void {
    this.#worker.postMessage(said, hand);
  }

  /** Puts it between WebRTC and the frames of one line, for good. Nothing goes through before
   * `whose` says whose they are. */
  line(end: End, video: boolean): number {
    const line: Line = { id: ++this.#lines, sends: end instanceof RTCRtpSender, video };
    if (isOld()) {
      const { readable, writable } = (end as Old).createEncodedStreams();
      this.#say({ say: "line", ...line, readable, writable }, [readable, writable]);
    } else {
      end.transform = new RTCRtpScriptTransform(this.#worker, line);
    }
    return line.id;
  }

  key(who: string, key: CryptoKey): void {
    this.#say({ say: "key", who, key });
  }

  whose(line: number, who?: string): void {
    this.#say({ say: "whose", id: line, who });
  }

  close(): void {
    this.#worker.terminate();
  }
}
