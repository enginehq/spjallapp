// Encrypts and decrypts, away from the page. What it has no key for, or what is not encrypted, goes
// nowhere: no frame leaves here as it came, whatever the server says of it.

import { clear, open, seal } from "./seal.ts";

type Frame = RTCEncodedVideoFrame | RTCEncodedAudioFrame;

/** Something that is sent or that comes, by a number that the page gave it. */
export interface Line {
  id: number;
  sends: boolean;
  video: boolean;
}

export interface Streams {
  readable: ReadableStream<Frame>;
  writable: WritableStream<Frame>;
}

export type ToWorker =
  | { say: "key"; who: string; key: CryptoKey }
  /** Whose the frames of a line are from now on. Of nobody nothing goes through. */
  | { say: "whose"; id: number; who?: string }
  | ({ say: "line" } & Line & Streams);

export type FromWorker =
  | { say: "ready" }
  /** What we send cannot be encrypted, so it is not sent. */
  | { say: "broken" }
  /** What came of somebody within the last second: whether any of it could be read. */
  | { say: "came"; who: string; read: boolean };

interface Scope {
  onmessage: ((event: { data: ToWorker }) => void) | null;
  onrtctransform: ((event: { transformer: Streams & { options: Line } }) => void) | null;
  postMessage(said: FromWorker): void;
}

const scope = self as unknown as Scope;
const keys = new Map<string, CryptoKey>();
const whose = new Map<number, string>();
const came = new Map<string, boolean>();

function begin({ id, sends, video, readable, writable }: Line & Streams): void {
  const through = new TransformStream<Frame, Frame>({
    async transform(frame, controller) {
      const who = whose.get(id);
      if (who === undefined) return;
      // Silence may have nothing in it.
      if (frame.data.byteLength > 0) {
        try {
          const key = keys.get(who);
          if (!key) throw new Error("there is no key");
          const plain = clear(video ? (frame as RTCEncodedVideoFrame).type : undefined);
          frame.data = await (sends ? seal : open)(frame.data, plain, key);
        } catch {
          if (sends) scope.postMessage({ say: "broken" });
          else came.set(who, came.get(who) ?? false);
          return;
        }
        if (!sends) came.set(who, true);
      }
      controller.enqueue(frame);
    },
  });
  // It ends with the connection.
  readable.pipeThrough(through).pipeTo(writable).catch(() => {});
}

scope.onmessage = ({ data }) => {
  if (data.say === "key") keys.set(data.who, data.key);
  else if (data.say === "line") begin(data);
  else if (data.who === undefined) whose.delete(data.id);
  else whose.set(data.id, data.who);
};

// Firefox and Safari hand over the frames this way.
scope.onrtctransform = ({ transformer }) => {
  const { readable, writable, options } = transformer;
  begin({ ...options, readable, writable });
};

setInterval(() => {
  for (const [who, read] of came) scope.postMessage({ say: "came", who, read });
  came.clear();
}, 1000);

scope.postMessage({ say: "ready" });
