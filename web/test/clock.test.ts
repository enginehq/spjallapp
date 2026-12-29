import assert from "node:assert/strict";
import { test } from "node:test";
import { at, ends } from "../src/clock.ts";

const DAY = 24 * 60 * 60 * 1000;

test("it is done once, at its time, also when that is a month away", ({ mock }) => {
  mock.timers.enable({ apis: ["setTimeout", "Date"], now: 1000 });
  let done = 0;
  at(1000 + 30 * DAY, () => done++);
  mock.timers.tick(30 * DAY - 1);
  assert.equal(done, 0);
  mock.timers.tick(1);
  assert.equal(done, 1);
  mock.timers.tick(DAY);
  assert.equal(done, 1);
  at(1000, () => done++);
  assert.equal(done, 2);
});

test("a computer that slept past it does it soon after", ({ mock }) => {
  mock.timers.enable({ apis: ["setTimeout", "Date"], now: 0 });
  let done = 0;
  at(DAY, () => done++);
  mock.timers.setTime(2 * DAY);
  mock.timers.tick(5000);
  assert.equal(done, 1);
});

test("it is not done after all", ({ mock }) => {
  mock.timers.enable({ apis: ["setTimeout", "Date"], now: 0 });
  const not = at(DAY, () => assert.fail());
  mock.timers.tick(DAY - 1);
  not();
  mock.timers.tick(DAY);
});

test("an answer that was long on its way does not give more time", () => {
  assert.equal(ends({ asked: 1000, left: 60_000, until: 0 }, 9000), 61_000);
  // This clock is an hour behind the server's, and that does not matter either.
  assert.equal(ends({ asked: 1000, left: 60_000, until: 3_661_000 }, 9000), 61_000);
  assert.equal(ends({ asked: 1000, until: 61_000 }, 9000), 61_000);
  assert.equal(ends({ asked: 1000, until: 5000 }, 9000), undefined);
});
