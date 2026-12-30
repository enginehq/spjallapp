import assert from "node:assert/strict";
import { test } from "node:test";
import { beginsWith, layers, withBeginning, withRepeats } from "../src/connection.ts";
import { address } from "../src/wire.ts";

test("lost voices are sent once more", () => {
  const offer = "v=0\r\na=rtpmap:111 opus/48000/2\r\na=rtcp-fb:111 transport-cc\r\na=rtpmap:63 red/48000/2\r\n";
  assert.equal(
    withRepeats(offer),
    "v=0\r\na=rtpmap:111 opus/48000/2\r\na=rtcp-fb:111 nack\r\na=rtcp-fb:111 transport-cc\r\na=rtpmap:63 red/48000/2\r\n",
  );
});

test("a small camera is sent in fewer sizes", () => {
  const smaller = (width: number, height: number) =>
    layers("camera", [width, height]).map((one) => one.smaller);
  assert.deepEqual(smaller(1280, 720), [4, 2, 1]);
  assert.deepEqual(smaller(720, 1280), [4, 2, 1]);
  assert.deepEqual(smaller(640, 480), [2, 1]);
  assert.deepEqual(smaller(320, 240), [1]);
  assert.deepEqual(layers("camera", [1280, 720]).map((one) => one.bits), [160_000, 450_000, 1_700_000]);
  assert.deepEqual(layers("microphone", [0, 0]), []);
});

test("where a server is", () => {
  assert.equal(address("https://a.is/calls/"), "wss://a.is/calls/v1");
  assert.equal(address("ws://127.0.0.1:7"), "ws://127.0.0.1:7/v1");
});

test("the first video begins with enough", () => {
  assert.equal(beginsWith("screen", layers("screen", [1280, 720])), 4_725_000);
  assert.equal(beginsWith("camera", layers("camera", [1280, 720])), 1_000_000);
  assert.equal(beginsWith("camera", layers("camera", [320, 240])), 144_000);
  const section = (mid: number) =>
    `m=video 9 X 96 97\r\na=mid:${mid}\r\na=rtpmap:96 VP8/90000\r\na=rtpmap:97 rtx/90000\r\na=fmtp:97 apt=96\r\n`;
  const answer = `v=0\r\n${section(1)}${section(11)}`;
  const says = "a=rtpmap:96 VP8/90000\r\na=fmtp:96 x-google-start-bitrate=1000\r\n";
  assert.equal(
    withBeginning(answer, "1", 1_000_000),
    `v=0\r\n${section(1).replace("a=rtpmap:96 VP8/90000\r\n", says)}${section(11)}`,
  );
  assert.equal(withBeginning(answer, "2", 1_000_000), answer);
});
