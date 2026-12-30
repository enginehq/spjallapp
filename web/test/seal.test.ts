import assert from "node:assert/strict";
import { test } from "node:test";
import { clear, framesKey, open, seal } from "../src/seal.ts";

const frame = Uint8Array.from({ length: 100 }, (_, i) => i);
const mine = await framesKey(new Uint8Array(32).fill(1).buffer);
const other = await framesKey(new Uint8Array(32).fill(2).buffer);

test("what was encrypted comes out again, and only its beginning can be read", async () => {
  for (const [sort, plain] of [["key", 10], ["delta", 3], [undefined, 1]] as const) {
    assert.equal(clear(sort), plain);
    const sealed = new Uint8Array(await seal(frame.buffer, plain, mine));
    assert.deepEqual(sealed.subarray(0, plain), frame.subarray(0, plain));
    assert.ok(!Buffer.from(sealed).includes(Buffer.from(frame.subarray(plain, plain + 8))));
    assert.deepEqual([...sealed.subarray(-2)], [12, 0]);
    assert.deepEqual(new Uint8Array(await open(sealed.buffer, plain, mine)), frame);
  }
  // Never the same twice.
  assert.notDeepEqual(await seal(frame.buffer, 3, mine), await seal(frame.buffer, 3, mine));
  // Silence can be a single byte.
  const silence = Uint8Array.of(0xf8).buffer;
  assert.deepEqual(await open(await seal(silence, 1, mine), 1, mine), silence);
});

test("nothing else comes out", async () => {
  const sealed = new Uint8Array(await seal(frame.buffer, 3, mine));
  const fails = (bytes: Uint8Array<ArrayBuffer>, key = mine) =>
    assert.rejects(open(bytes.slice().buffer, 3, key));
  await fails(sealed, other);
  for (const at of [0, 5, sealed.length - 5, sealed.length - 2, sealed.length - 1]) {
    const changed = sealed.slice();
    changed[at]! ^= 1;
    await fails(changed);
  }
  // Not encrypted, too short, and nothing.
  for (const bytes of [frame, sealed.slice(0, 20), sealed.slice(-16), new Uint8Array()]) await fails(bytes);
});

test("what the app adds to its pictures is taken off", async () => {
  const sealed = new Uint8Array(await seal(frame.buffer, 3, mine));
  const note = [1, 2, 3, 4, 5, 6].map((byte) => byte ^ 0xff);
  const letters = [...new TextEncoder().encode("LKTS")];
  const with_ = (long: number) => Uint8Array.of(...sealed, ...note, long ^ 0xff, ...letters);
  assert.deepEqual(new Uint8Array(await open(with_(11).buffer, 3, mine)), frame);
  for (const long of [0, 4, 10, 255]) await assert.rejects(open(with_(long).buffer, 3, mine));
});
