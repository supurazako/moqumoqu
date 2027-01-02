import { readFileSync } from "node:fs";
import { initSync, encode_setup } from "../dist/wasm/moqumoqu_wasm.js";

initSync({
  module: readFileSync(
    new URL("../dist/wasm/moqumoqu_wasm_bg.wasm", import.meta.url)
  ),
});

export const encoder = new TextEncoder();

export const REQUEST_OK = Uint8Array.from([0x07, 0x00, 0x01, 0x00]);

export function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

export function flush() {
  return new Promise((resolve) => setImmediate(resolve));
}

export async function waitForWrites(streams, count = 1) {
  for (let attempt = 0; attempt < 50; attempt++) {
    if (streams.every((stream) => stream.writes.length >= count)) {
      return;
    }
    await flush();
  }
  throw new Error("timed out waiting for stream writes");
}

function controlFrame(kind, payload) {
  const frame = new Uint8Array(3 + payload.length);
  frame[0] = kind;
  frame[1] = (payload.length >> 8) & 0xff;
  frame[2] = payload.length & 0xff;
  frame.set(payload, 3);
  return frame;
}

export function subscribeOk(alias) {
  return controlFrame(0x04, Uint8Array.of(alias));
}

export function requestError(reason, code = 0x10) {
  const reasonBytes = encoder.encode(reason);
  const payload = new Uint8Array(3 + reasonBytes.length);
  payload[0] = code;
  payload[1] = 0;
  payload[2] = reasonBytes.length;
  payload.set(reasonBytes, 3);
  return controlFrame(0x05, payload);
}

export function makeBidiStream() {
  let controller;
  const writes = [];
  const readable = new ReadableStream({
    start(streamController) {
      controller = streamController;
    },
  });
  const writable = new WritableStream({
    write(chunk) {
      writes.push(new Uint8Array(chunk));
    },
    close() {},
    abort() {},
  });
  return {
    stream: { readable, writable },
    writes,
    respond(bytes) {
      controller.enqueue(bytes);
    },
  };
}

const serverSetup = encode_setup(encoder.encode("/"), encoder.encode("localhost"));

export class FakeWebTransport {
  constructor() {
    this.protocol = "moqt-22";
    this.ready = Promise.resolve();
    this.closed = new Promise(() => {});
    this.closedByClient = false;
    this.uniWrites = [];
    let incomingController;
    this.incomingUnidirectionalStreams = new ReadableStream({
      start(controller) {
        incomingController = controller;
        controller.enqueue(
          new ReadableStream({
            start(streamController) {
              streamController.enqueue(serverSetup);
            },
          })
        );
      },
    });
    this.incomingController = incomingController;
  }

  createBidirectionalStream() {
    return Promise.resolve(makeBidiStream().stream);
  }

  createUnidirectionalStream() {
    const writes = this.uniWrites;
    return Promise.resolve(
      new WritableStream({
        write(chunk) {
          writes.push(new Uint8Array(chunk));
        },
        close() {},
        abort() {},
      })
    );
  }

  pushIncomingData(bytes) {
    this.incomingController.enqueue(
      new ReadableStream({
        start(controller) {
          controller.enqueue(bytes);
          controller.close();
        },
      })
    );
  }

  close() {
    this.closedByClient = true;
  }
}

export function installFakeTransports(t) {
  const queue = [];
  const previous = globalThis.WebTransport;
  globalThis.WebTransport = class {
    constructor() {
      const transport = queue.shift();
      if (!transport) {
        throw new Error("no fake WebTransport queued");
      }
      return transport;
    }
  };
  t.after(() => {
    globalThis.WebTransport = previous;
  });
  return {
    enqueue(transport) {
      queue.push(transport);
    },
  };
}
