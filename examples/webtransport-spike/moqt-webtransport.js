// Minimal browser MOQT draft-22 client over WebTransport.
//
// Stream plumbing lives in JavaScript; MOQT encoding and decoding is delegated
// to the Rust `moqumoqu` codecs compiled to WebAssembly.

import init, * as moq from "./wasm/moqumoqu_wasm.js";

const encoder = new TextEncoder();
const decoder = new TextDecoder();

// MOQT draft-22 control message types used in this spike.
const MSG_REQUEST_ERROR = 0x05n;
const MSG_REQUEST_OK = 0x07n;
const MSG_SUBSCRIBE_OK = 0x04n;
const MSG_SETUP = 0x2f00n;

// ControlFrame.status() values returned by the WASM wrapper.
const FRAME_NEED_MORE = 0;
const FRAME_INVALID = 1;
const FRAME_OK = 2;

export async function loadMoqumoquWasm() {
  await init();
}

function concatBytes(left, right) {
  const out = new Uint8Array(left.length + right.length);
  out.set(left, 0);
  out.set(right, left.length);
  return out;
}

/** Reads complete MOQT control messages from one readable stream. */
class ControlFrameReader {
  constructor(readable) {
    this.reader = readable.getReader();
    this.buffer = new Uint8Array(0);
  }

  async next() {
    while (true) {
      const frame = moq.parse_control_frame(this.buffer);
      const status = frame.status();
      if (status === FRAME_OK) {
        const kind = frame.kind();
        const payload = frame.payload();
        const consumed = frame.consumed();
        frame.free();
        this.buffer = this.buffer.slice(consumed);
        return { kind, payload };
      }
      frame.free();
      if (status === FRAME_INVALID) {
        throw new Error("invalid MOQT control frame");
      }
      const { value, done } = await this.reader.read();
      if (done) {
        throw new Error("MOQT control stream closed");
      }
      this.buffer = concatBytes(this.buffer, value);
    }
  }

  cancel() {
    this.reader.cancel().catch(() => {});
  }
}

async function readStreamBytes(readable) {
  const reader = readable.getReader();
  const chunks = [];
  let total = 0;
  while (true) {
    const { value, done } = await reader.read();
    if (done) {
      break;
    }
    chunks.push(value);
    total += value.length;
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.length;
  }
  return out;
}

function decodeRequestError(payload) {
  const info = moq.parse_request_error(payload);
  try {
    return `code ${info.code()}: ${info.reason()}`;
  } finally {
    info.free();
  }
}

/**
 * One browser MOQT session over WebTransport.
 *
 * This spike supports one published track and one subscribed track over the
 * same WebTransport session. The WebTransport streams map 1:1 to the relay's
 * QUIC streams through `webtransport-gateway`.
 */
export class MoqtWebTransportClient {
  constructor(options) {
    this.url = options.url;
    this.serverCertificateHashes = options.serverCertificateHashes ?? null;
    this.namespace = options.namespace ?? "moqumoqu";
    this.track = options.track ?? "text";
    this.onMessage = options.onMessage ?? (() => {});
    this.onStatus = options.onStatus ?? (() => {});

    this.transport = null;
    this.controlWriter = null;
    this.serverControlReader = null;
    this.publishWriter = null;
    this.subscribeWriter = null;
    this.subscriptionAlias = null;
    // Client-initiated request IDs are even; the relay uses odd IDs.
    this.nextRequestId = 0n;
    this.nextGroupId = BigInt(Date.now());
    this.closedByUser = false;
    this.connected = false;
  }

  setStatus(state, detail = "") {
    this.onStatus(state, detail);
  }

  async connect() {
    this.closedByUser = false;
    this.setStatus("connecting");
    try {
      await this.openTransport();
      await this.exchangeSetup();
      await this.publishTrack();
      await this.subscribeTrack();
      this.startIncomingDataLoop();
      this.connected = true;
      this.setStatus("connected");
    } catch (error) {
      this.connected = false;
      this.setStatus("error", String(error?.message ?? error));
      this.closedByUser = true;
      this.transport?.close();
      this.transport = null;
      throw error;
    }
  }

  async openTransport() {
    const options = { protocols: ["moqt-22"] };
    if (this.serverCertificateHashes) {
      options.serverCertificateHashes = this.serverCertificateHashes;
    }
    const transport = new WebTransport(this.url, options);
    this.transport = transport;
    await transport.ready;
    if (transport.protocol !== "moqt-22") {
      throw new Error(`expected moqt-22 WebTransport subprotocol, got "${transport.protocol}"`);
    }
    transport.closed.then(
      () => {
        if (!this.closedByUser) {
          this.connected = false;
          this.setStatus("disconnected", "transport closed");
        }
      },
      (error) => {
        if (!this.closedByUser) {
          this.connected = false;
          this.setStatus("error", String(error?.message ?? error));
        }
      },
    );
  }

  async exchangeSetup() {
    const { transport } = this;
    const controlStream = await transport.createUnidirectionalStream();
    this.controlWriter = controlStream.getWriter();
    await this.controlWriter.write(
      moq.encode_setup(encoder.encode("/"), encoder.encode("localhost")),
    );

    // The relay opens its server control stream right after accepting SETUP.
    const incoming = transport.incomingUnidirectionalStreams.getReader();
    this.incomingReader = incoming;
    const first = await incoming.read();
    if (first.done) {
      throw new Error("server opened no unidirectional stream");
    }
    this.serverControlReader = new ControlFrameReader(first.value);
    const serverSetup = await this.serverControlReader.next();
    if (serverSetup.kind !== MSG_SETUP) {
      throw new Error(`expected server SETUP, got ${serverSetup.kind.toString(16)}`);
    }
    this.readServerControlLoop().catch((error) => {
      if (!this.closedByUser) {
        this.connected = false;
        this.setStatus("error", String(error?.message ?? error));
      }
    });
  }

  async readServerControlLoop() {
    while (true) {
      const message = await this.serverControlReader.next();
      if (message.kind === 0x10n) {
        // GOAWAY: let the relay drain this session.
        this.setStatus("disconnected", "relay sent GOAWAY");
        break;
      }
    }
  }

  async publishTrack() {
    const stream = await this.transport.createBidirectionalStream();
    this.publishWriter = stream.writable.getWriter();
    const requestId = this.nextRequestId;
    this.nextRequestId += 2n;
    await this.publishWriter.write(
      moq.encode_publish(
        requestId,
        encoder.encode(this.namespace),
        encoder.encode(this.track),
        0n,
      ),
    );
    const reader = new ControlFrameReader(stream.readable);
    const response = await reader.next();
    if (response.kind === MSG_REQUEST_OK) {
      return;
    }
    if (response.kind === MSG_REQUEST_ERROR) {
      throw new Error(`PUBLISH rejected (${decodeRequestError(response.payload)})`);
    }
    throw new Error(`unexpected PUBLISH response 0x${response.kind.toString(16)}`);
  }

  async subscribeTrack() {
    const stream = await this.transport.createBidirectionalStream();
    this.subscribeWriter = stream.writable.getWriter();
    const requestId = this.nextRequestId;
    this.nextRequestId += 2n;
    await this.subscribeWriter.write(
      moq.encode_subscribe(
        requestId,
        encoder.encode(this.namespace),
        encoder.encode(this.track),
      ),
    );
    const reader = new ControlFrameReader(stream.readable);
    const response = await reader.next();
    if (response.kind === MSG_REQUEST_ERROR) {
      throw new Error(`SUBSCRIBE rejected (${decodeRequestError(response.payload)})`);
    }
    if (response.kind !== MSG_SUBSCRIBE_OK) {
      throw new Error(`unexpected SUBSCRIBE response 0x${response.kind.toString(16)}`);
    }
    this.subscriptionAlias = moq.parse_subscribe_ok(response.payload);
  }

  startIncomingDataLoop() {
    this.dataLoop = this.acceptDataStreams(this.incomingReader).catch((error) => {
      if (!this.closedByUser) {
        this.setStatus("error", String(error?.message ?? error));
      }
    });
  }

  async acceptDataStreams(reader) {
    while (true) {
      const { value: stream, done } = await reader.read();
      if (done) {
        return;
      }
      this.handleDataStream(stream).catch((error) => {
        console.error("data stream failed:", error);
      });
    }
  }

  async handleDataStream(stream) {
    const bytes = await readStreamBytes(stream);
    const summary = moq.parse_data_stream(bytes);
    try {
      if (summary.track_alias() !== this.subscriptionAlias) {
        return;
      }
      const count = summary.object_count();
      for (let index = 0; index < count; index++) {
        const payload = summary.payload(index);
        if (!payload) {
          continue;
        }
        this.onMessage({
          text: decoder.decode(payload),
          groupId: summary.group_id(),
          trackAlias: summary.track_alias(),
        });
      }
    } finally {
      summary.free();
    }
  }

  async publish(text) {
    if (!this.connected) {
      throw new Error("MOQT session is not connected");
    }
    const groupId = this.nextGroupId++;
    const bytes = moq.encode_object_stream(0n, groupId, encoder.encode(text));
    const stream = await this.transport.createUnidirectionalStream();
    const writer = stream.getWriter();
    try {
      await writer.write(bytes);
      await writer.close();
    } catch (error) {
      writer.releaseLock();
      throw error;
    }
  }

  close() {
    this.closedByUser = true;
    this.connected = false;
    this.serverControlReader?.cancel();
    this.transport?.close();
    this.transport = null;
    this.setStatus("disconnected");
  }
}
