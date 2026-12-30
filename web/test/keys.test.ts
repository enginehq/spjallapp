import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { keyOf, read } from "../src/keys.ts";
import { framesKey, open, seal } from "../src/seal.ts";

const known: { link: string; id: string; who: string; key: string; frames: string }[] = JSON.parse(
  readFileSync(new URL("keys.json", import.meta.url), "utf8"),
);
/** The app does not take these either: crates/meet/src/link.rs. */
const bad: string[] = JSON.parse(readFileSync(new URL("bad-links.json", import.meta.url), "utf8"));
const hex = (buffer: ArrayBuffer) => Buffer.from(buffer).toString("hex");

test("keys are the ones the app makes", async () => {
  for (const { link, id, who, key, frames } of known) {
    const found = read(new URL(link))!;
    assert.equal(found.id, id);
    const made = await keyOf(found, who);
    assert.equal(hex(made), key);
    // And what the frames themselves are encrypted with.
    const raw = await crypto.subtle.importKey("raw", Buffer.from(frames, "hex"), "AES-GCM", false, ["encrypt"]);
    const sealed = await seal(new Uint8Array([1, 2, 3]).buffer, 1, raw);
    assert.equal(hex(await open(sealed, 1, await framesKey(made))), "010203");
  }
});

test("a link that is not whole is no link", () => {
  for (const link of bad) assert.equal(read(new URL(link)), undefined, link);
});
