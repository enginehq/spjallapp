import assert from "node:assert/strict";
import { test } from "node:test";
import { beside, places } from "../src/places.ts";

test("tiles stay inside and apart", () => {
  for (let n = 1; n <= 31; n++) {
    for (const [w, h] of [[1280, 640], [360, 600], [200, 200], [640, 200], [800, 120]] as const) {
      for (const at of [places(n, w, h), beside(n - 1, w, h)]) {
        assert.equal(at.length, n);
        at.forEach(([x, y, tw, th], i) => {
          assert.ok(x > -0.01 && y > -0.01 && x + tw < w + 0.01 && y + th < h + 0.01);
          assert.ok(tw > 0 && th > 0);
          for (const [ox, oy, ow, oh] of at.slice(0, i)) {
            assert.ok(x >= ox + ow || ox >= x + tw || y >= oy + oh || oy >= y + th);
          }
        });
      }
    }
  }
});
