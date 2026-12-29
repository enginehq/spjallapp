import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { keyOf, read } from "../src/keys.ts";
import { sealed } from "../src/sealed.ts";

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
    // What LiveKit makes of it, for the frames themselves.
    const material = await crypto.subtle.importKey("raw", made, "HKDF", false, ["deriveBits"]);
    const salt = new TextEncoder().encode("LKFrameEncryptionKey");
    const info = new ArrayBuffer(128);
    const last = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt, info }, material, 128);
    assert.equal(hex(last), frames);
  }
});

test("a link that is not whole is no link", () => {
  for (const link of bad) assert.equal(read(new URL(link)), undefined, link);
});

test("the server cannot turn encryption off", () => {
  const off = { enabled: false, encrypted: false, trackId: "x" };
  assert.deepEqual(sealed({ kind: "enable", data: off }).data.enabled, true);
  for (const kind of ["decode", "setEncrypted", "updateCodec"]) {
    assert.deepEqual(sealed({ kind, data: off }), { kind, data: { ...off, encrypted: true } });
  }
  const key = { kind: "setKey", data: { key: 1 } };
  assert.equal(sealed(key), key);
});
