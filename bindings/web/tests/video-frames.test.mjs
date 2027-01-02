import test from "node:test";
import assert from "node:assert/strict";
import {
  VIDEO_HEIGHT,
  VIDEO_RAW_BYTES,
  VIDEO_STRIDE,
  VIDEO_WIDTH,
  decodeRle,
  encodeRle,
  packRgba,
  unpackRgba,
} from "../../../examples/live-video/frames.js";

test("video frame codec uses native 1-bit layout and RLE pairs", () => {
  assert.equal(VIDEO_WIDTH, 160);
  assert.equal(VIDEO_HEIGHT, 120);
  assert.equal(VIDEO_STRIDE, 20);
  assert.equal(VIDEO_RAW_BYTES, 2400);

  const rgba = new Uint8ClampedArray(VIDEO_WIDTH * VIDEO_HEIGHT * 4);
  for (let index = 3; index < rgba.length; index += 4) {
    rgba[index] = 255;
  }
  function setWhite(x, y) {
    const offset = (y * VIDEO_WIDTH + x) * 4;
    rgba[offset] = 255;
    rgba[offset + 1] = 255;
    rgba[offset + 2] = 255;
  }
  setWhite(0, 0);
  setWhite(8, 0);
  setWhite(7, 1);

  const raw = packRgba(rgba);
  assert.equal(raw.length, VIDEO_RAW_BYTES);
  assert.equal(raw[0], 0x80);
  assert.equal(raw[1], 0x80);
  assert.equal(raw[VIDEO_STRIDE], 0x01);

  const rgbaOut = unpackRgba(raw);
  assert.equal(rgbaOut.length, VIDEO_WIDTH * VIDEO_HEIGHT * 4);
  assert.deepEqual(Array.from(rgbaOut.slice(0, 4)), [255, 255, 255, 255]);
  assert.deepEqual(Array.from(rgbaOut.slice(4, 8)), [0, 0, 0, 255]);
  assert.deepEqual(Array.from(rgbaOut.slice(8 * 4, 8 * 4 + 4)), [255, 255, 255, 255]);

  assert.deepEqual(
    Array.from(encodeRle(Uint8Array.of(0, 0, 0, 1, 1, 2))),
    [3, 0, 2, 1, 1, 2]
  );

  const allWhite = new Uint8Array(VIDEO_RAW_BYTES).fill(0xff);
  const encodedWhite = encodeRle(allWhite);
  const expected = [];
  let remaining = VIDEO_RAW_BYTES;
  while (remaining > 0) {
    const run = Math.min(255, remaining);
    expected.push(run, 255);
    remaining -= run;
  }
  assert.deepEqual(Array.from(encodedWhite), expected);
  assert.deepEqual(Array.from(decodeRle(encodedWhite)), Array.from(allWhite));

  const mixed = new Uint8Array(VIDEO_RAW_BYTES);
  for (let index = 0; index < mixed.length; index += 1) {
    mixed[index] = (index * 37) & 0xff;
  }
  assert.deepEqual(Array.from(decodeRle(encodeRle(mixed))), Array.from(mixed));
});

test("decodeRle rejects malformed frames", () => {
  assert.throws(() => decodeRle(Uint8Array.of(1)), /truncated RLE pair/);
  assert.throws(
    () => decodeRle(Uint8Array.of(1, 0)),
    /decoded to 1 bytes, expected 2400/
  );
  assert.throws(
    () => decodeRle(Uint8Array.of(255, 0), 1),
    /larger than expected/
  );
  assert.throws(
    () => decodeRle(new Uint8Array(VIDEO_RAW_BYTES * 2 + 2)),
    /exceeds maximum size/
  );
});
