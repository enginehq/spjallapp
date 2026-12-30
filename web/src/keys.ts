// What a link says, and the keys that come from it. The same is in crates/meet/src/link.rs, and
// test/keys.json holds both to it.

export interface Link {
  id: string;
  /** What everything is encrypted with. It must never go anywhere: not to the server, not into a
   * log, not into the browser's storage. */
  secret: Uint8Array<ArrayBuffer>;
}

const ID = 16;
const SECRET = 32;

/** Nothing when the link is not whole. */
export function read(address: URL): Link | undefined {
  const id = /^\/call\/([^/]+)$/.exec(address.pathname)?.[1];
  const secret = bytes(address.hash.slice(1));
  return id && bytes(id)?.length === ID && secret?.length === SECRET ? { id, secret } : undefined;
}

function bytes(text: string): Uint8Array<ArrayBuffer> | undefined {
  if (!/^[A-Za-z0-9_-]+$/.test(text)) return undefined;
  try {
    const usual = text.replaceAll("-", "+").replaceAll("_", "/");
    const binary = atob(usual);
    // The last letter has bits to spare. With anything in them it is another text for the same
    // bytes, which the app does not take.
    if (btoa(binary).replace(/=+$/, "") !== usual) return undefined;
    return Uint8Array.from(binary, (letter) => letter.charCodeAt(0));
  } catch {
    return undefined;
  }
}

/**
 * The key that `who` sends under. Everybody has one of their own, so that the server cannot pass
 * one person's voice off as another's, and no two people ever use the same key for two things.
 */
export async function keyOf(link: Link, who: string): Promise<ArrayBuffer> {
  const text = new TextEncoder();
  const secret = await crypto.subtle.importKey("raw", link.secret, "HKDF", false, ["deriveBits"]);
  return crypto.subtle.deriveBits(
    {
      name: "HKDF",
      hash: "SHA-256",
      salt: text.encode(link.id),
      info: text.encode(`spjallapp call link 1\0${who}`),
    },
    secret,
    256,
  );
}
