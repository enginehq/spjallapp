import assert from "node:assert/strict";
import { test } from "node:test";
import { Locks } from "../src/locks.ts";

test("a moment's trouble does not lock anybody", () => {
  const locks = new Locks();
  // Three times over the whole call, and a minute in between.
  for (let i = 0; i < 3; i++) locks.failed("anna", i * 60_000);
  assert.ok(!locks.has("anna"));
  for (let i = 0; i < 3; i++) locks.failed("bjorn", i * 1000);
  assert.ok(locks.has("bjorn") && !locks.has("anna"));
  assert.deepEqual(locks.all(), ["bjorn"]);
});

test("whoever can be read again is not locked any longer", () => {
  const locks = new Locks();
  for (let i = 0; i < 3; i++) locks.failed("anna", i * 1000);
  // What came before it was locked says nothing.
  for (const came of [500, 500, 500.1]) locks.looked("anna", came);
  assert.ok(locks.has("anna"));
  // Another track has begun, and nothing has come out of it.
  for (const came of [0, 0]) locks.looked("anna", came);
  assert.ok(locks.has("anna"));
  locks.looked("anna", 12);
  assert.ok(!locks.has("anna"));
  // And it takes as much as the first time to lock them again.
  locks.failed("anna", 4000);
  assert.ok(!locks.has("anna"));
});
