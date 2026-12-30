// Encrypting the pictures and the sound, one frame at a time, as the app does it: libwebrtc's
// FrameCryptor. After what was encrypted come the number that was used once, how long that is, and
// the number of the key.

/** In bytes. */
const ONCE = 12;
const TAG = 16;
/** Everybody in a call by a link has one key, and never another. */
const KEY = 0;

/** What the app adds to the end of a picture, for itself, ends with these letters, "LKTS". */
const NOTE = [0x4c, 0x4b, 0x54, 0x53];

/** What the frames of whoever has this key are encrypted with. Nothing can read it back. */
export async function framesKey(key: ArrayBuffer): Promise<CryptoKey> {
  const material = await crypto.subtle.importKey("raw", key, "HKDF", false, ["deriveKey"]);
  const salt = new TextEncoder().encode("LKFrameEncryptionKey");
  return crypto.subtle.deriveKey(
    { name: "HKDF", hash: "SHA-256", salt, info: new Uint8Array(128) },
    material,
    { name: "AES-GCM", length: 128 },
    false,
    ["encrypt", "decrypt"],
  );
}

/** How many bytes at the beginning stay as they are: what WebRTC and the call server have to see to
 * pass it on. `sort` is that of a video's frame. */
export function clear(sort?: string): number {
  if (sort === undefined) return 1;
  return sort === "key" ? 10 : 3;
}

export async function seal(frame: ArrayBuffer, clear: number, key: CryptoKey): Promise<ArrayBuffer> {
  const head = new Uint8Array(frame, 0, Math.min(clear, frame.byteLength));
  const once = crypto.getRandomValues(new Uint8Array(ONCE));
  const how = { name: "AES-GCM", iv: once, additionalData: head };
  const hidden = await crypto.subtle.encrypt(how, key, new Uint8Array(frame, head.length));
  const out = new Uint8Array(head.length + hidden.byteLength + ONCE + 2);
  out.set(head);
  out.set(new Uint8Array(hidden), head.length);
  out.set(once, head.length + hidden.byteLength);
  out.set([ONCE, KEY], out.length - 2);
  return out.buffer;
}

/** Fails when it is not encrypted, or with another key. */
export async function open(frame: ArrayBuffer, clear: number, key: CryptoKey): Promise<ArrayBuffer> {
  const all = withoutNote(new Uint8Array(frame));
  const once = all.length - 2 - ONCE;
  if (all.at(-2) !== ONCE || all.at(-1) !== KEY || once < clear + TAG) {
    throw new Error("it is not encrypted");
  }
  const head = all.subarray(0, clear);
  const how = { name: "AES-GCM", iv: all.subarray(once, once + ONCE), additionalData: head };
  const shown = await crypto.subtle.decrypt(how, key, all.subarray(clear, once));
  const out = new Uint8Array(clear + shown.byteLength);
  out.set(head);
  out.set(new Uint8Array(shown), clear);
  return out.buffer;
}

function withoutNote(all: Uint8Array<ArrayBuffer>): Uint8Array<ArrayBuffer> {
  const end = all.length - NOTE.length;
  if (end < 1 || NOTE.some((letter, i) => all[end + i] !== letter)) return all;
  // Its length, with that itself and the letters.
  const long = all[end - 1]! ^ 0xff;
  return long > NOTE.length && long <= all.length ? all.subarray(0, all.length - long) : all;
}
