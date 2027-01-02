// Shared 1-bit video frame codec for the local live-video example.
//
// The wire payload matches the native `.bar` frame payloads used by the
// companion video-tool: 160x120 packed 1-bit rows (20-byte stride, MSB first,
// 1 = white, 0 = black), byte-level RLE encoded as (count, value) pairs.

export const VIDEO_WIDTH = 160;
export const VIDEO_HEIGHT = 120;
export const VIDEO_FPS = 10;
export const VIDEO_STRIDE = Math.ceil(VIDEO_WIDTH / 8);
export const VIDEO_RAW_BYTES = VIDEO_STRIDE * VIDEO_HEIGHT;

export function encodeRle(raw) {
  if (!(raw instanceof Uint8Array)) {
    throw new TypeError("raw frame must be a Uint8Array");
  }
  const out = new Uint8Array(raw.length * 2);
  let outLength = 0;
  let index = 0;
  while (index < raw.length) {
    const value = raw[index];
    let run = 1;
    while (
      run < 255 &&
      index + run < raw.length &&
      raw[index + run] === value
    ) {
      run += 1;
    }
    out[outLength] = run;
    out[outLength + 1] = value;
    outLength += 2;
    index += run;
  }
  return out.slice(0, outLength);
}

export function decodeRle(payload, rawLength = VIDEO_RAW_BYTES) {
  if (!(payload instanceof Uint8Array)) {
    throw new TypeError("frame payload must be a Uint8Array");
  }
  if (payload.length % 2 !== 0) {
    throw new Error("truncated RLE pair");
  }
  if (payload.length > rawLength * 2) {
    throw new Error("RLE frame exceeds maximum size");
  }
  const raw = new Uint8Array(rawLength);
  let offset = 0;
  for (let index = 0; index < payload.length; index += 2) {
    const count = payload[index];
    const value = payload[index + 1];
    if (offset + count > rawLength) {
      throw new Error("RLE frame is larger than expected");
    }
    raw.fill(value, offset, offset + count);
    offset += count;
  }
  if (offset !== rawLength) {
    throw new Error(
      `RLE frame decoded to ${offset} bytes, expected ${rawLength}`
    );
  }
  return raw;
}

export function packRgba(
  rgba,
  width = VIDEO_WIDTH,
  height = VIDEO_HEIGHT,
  threshold = 128
) {
  if (rgba.length !== width * height * 4) {
    throw new Error("RGBA frame has the wrong size");
  }
  const stride = Math.ceil(width / 8);
  const raw = new Uint8Array(stride * height);
  let pixel = 0;
  for (let y = 0; y < height; y += 1) {
    const row = y * stride;
    for (let x = 0; x < width; x += 1) {
      const index = pixel * 4;
      const luma =
        (rgba[index] * 77 + rgba[index + 1] * 150 + rgba[index + 2] * 29) >>
        8;
      if (luma >= threshold) {
        raw[row + (x >> 3)] |= 0x80 >> (x & 7);
      }
      pixel += 1;
    }
  }
  return raw;
}

export function unpackRgba(raw, width = VIDEO_WIDTH, height = VIDEO_HEIGHT) {
  const stride = Math.ceil(width / 8);
  if (raw.length !== stride * height) {
    throw new Error("1-bit frame has the wrong size");
  }
  const rgba = new Uint8ClampedArray(width * height * 4);
  let pixel = 0;
  for (let y = 0; y < height; y += 1) {
    const row = y * stride;
    for (let x = 0; x < width; x += 1) {
      const bit = (raw[row + (x >> 3)] >> (7 - (x & 7))) & 1;
      const value = bit ? 255 : 0;
      const index = pixel * 4;
      rgba[index] = value;
      rgba[index + 1] = value;
      rgba[index + 2] = value;
      rgba[index + 3] = 255;
      pixel += 1;
    }
  }
  return rgba;
}
