import assert from "node:assert/strict";
import { test } from "node:test";
import { Locks } from "../src/locks.ts";

test("a moment's trouble does not lock anybody", () => {
  const locks = new Locks();
  for (const read of [false, false, true, false, false]) locks.came("anna", read);
  assert.ok(!locks.has("anna"));
  for (let i = 0; i < 3; i++) locks.came("bjorn", false);
  assert.ok(locks.has("bjorn") && !locks.has("anna"));
});

test("whoever can be read again is not locked any longer", () => {
  const locks = new Locks();
  for (let i = 0; i < 5; i++) locks.came("anna", false);
  assert.ok(locks.has("anna"));
  locks.came("anna", true);
  assert.ok(!locks.has("anna"));
  // And it takes as much as the first time to lock them again.
  locks.came("anna", false);
  assert.ok(!locks.has("anna"));
});
