// Browser MOQT draft-22 client over WebTransport.
//
// Session and stream plumbing live here; MOQT encoding and decoding are
// delegated to the Rust `moqumoqu` codecs compiled to WebAssembly.

import init, * as moq from "./wasm/moqumoqu_wasm.js";
import type {
  ConnectionState,
  MessageListener,
  MoqumoquMessage,
  StatusListener,
} from "./types.js";

const encoder = new TextEncoder();
const decoder = new TextDecoder();

const SUBPROTOCOL = "moqt-22";

// MOQT draft-22 control message types used by this client.
const MSG_REQUEST_ERROR = 0x05n;
const MSG_REQUEST_OK = 0x07n;
const MSG_SUBSCRIBE_OK = 0x04n;
const MSG_SETUP = 0x2f00n;
const MSG_GOAWAY = 0x10n;

// ControlFrame.status() values returned by the WASM wrapper.
const FRAME_INVALID = 1;
const FRAME_OK = 2;

interface WebTransportInit extends WebTransportOptions {
  // Not yet in TypeScript's DOM lib, but supported by browsers with MOQT
  // subprotocol negotiation.
  protocols?: string[];
}

export interface ServerCertificateHash {
  algorithm: "sha-256";
  value: Uint8Array<ArrayBuffer>;
}

export interface MoqtSessionOptions {
  /** WebTransport endpoint URL, for example `https://127.0.0.1:14435/`. */
  url: string | URL;
  /** Optional certificate hashes for short-lived local development certs. */
  serverCertificateHashes?: ServerCertificateHash[];
  /** Optional bearer token for a relay using `--auth-file`. */
  token?: string;
}

interface ControlMessage {
  kind: bigint;
  payload: Uint8Array;
}

interface PublishedTrack {
  namespace: string;
  track: string;
  alias: bigint;
  writer: WritableStreamDefaultWriter<Uint8Array>;
  reader: ControlFrameReader;
  nextGroupId: bigint;
}

interface Subscription {
  namespace: string;
  track: string;
  alias: bigint;
  writer: WritableStreamDefaultWriter<Uint8Array>;
  reader: ControlFrameReader;
}

interface PendingData {
  alias: bigint;
  groupId: bigint;
  payloads: Uint8Array[];
}

let wasmReady: Promise<unknown> | null = null;

async function ensureWasm(): Promise<void> {
  if (!wasmReady) {
    wasmReady = init().catch((error) => {
      wasmReady = null;
      throw error;
    });
  }
  await wasmReady;
}

/** Returns the SHA-256 hash used in `serverCertificateHashes`. */
export async function sha256CertificateHash(
  der: BufferSource
): Promise<Uint8Array<ArrayBuffer>> {
  const digest = await crypto.subtle.digest("SHA-256", der);
  return new Uint8Array(digest);
}

function concatBytes(left: Uint8Array, right: Uint8Array): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(left.length + right.length);
  out.set(left, 0);
  out.set(right, left.length);
  return out;
}

function trackKey(namespace: string, track: string): string {
  return namespace + "\u0000" + track;
}

function initialGroupId(): bigint {
  // Keep clock-based ordering while reducing collisions between publishers
  // that start in the same millisecond on the same track.
  return (BigInt(Date.now()) << 16n) | BigInt(Math.floor(Math.random() * 0x10000));
}

function decodeRequestError(payload: Uint8Array): string {
  const info = moq.parse_request_error(payload);
  try {
    const code = info.code();
    const reason = info.reason();
    if (code === 1n) {
      return "authorization failed (missing or invalid token)";
    }
    if (code === 4n) {
      return "malformed authorization token";
    }
    if (code === 5n) {
      return "expired authorization token";
    }
    return `code ${code}: ${reason}`;
  } finally {
    info.free();
  }
}

/** Reads complete MOQT control messages from one readable stream. */
class ControlFrameReader {
  private readonly reader: ReadableStreamDefaultReader<Uint8Array>;
  private buffer = new Uint8Array(0);

  constructor(readable: ReadableStream<Uint8Array>) {
    this.reader = readable.getReader();
  }

  async next(): Promise<ControlMessage> {
    while (true) {
      const frame = moq.parse_control_frame(this.buffer);
      const status = frame.status();
      if (status === FRAME_OK) {
        const message = {
          kind: frame.kind(),
          payload: frame.payload(),
        };
        this.buffer = this.buffer.slice(frame.consumed());
        frame.free();
        return message;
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

  cancel(): void {
    this.reader.cancel().catch(() => {});
  }
}

async function readStreamBytes(readable: ReadableStream): Promise<Uint8Array> {
  const reader = readable.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) {
        break;
      }
      const bytes = value as Uint8Array;
      chunks.push(bytes);
      total += bytes.length;
    }
  } finally {
    reader.releaseLock();
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.length;
  }
  return out;
}

/**
 * One browser MOQT draft-22 session over WebTransport.
 *
 * The client supports text and raw binary Objects on any number of tracks
 * within one session. A track is advertised with `publishTrack` before
 * `publish`/`publishBytes` sends Objects on it; `subscribe` can be called for
 * an existing track.
 */
export class MoqtSession {
  private readonly url: string | URL;
  private readonly serverCertificateHashes?: ServerCertificateHash[];
  private readonly authToken: Uint8Array;
  private state: ConnectionState = "disconnected";
  private transport: WebTransport | null = null;
  private controlWriter: WritableStreamDefaultWriter<Uint8Array> | null = null;
  private serverControlReader: ControlFrameReader | null = null;
  private incomingReader: ReadableStreamDefaultReader<ReadableStream> | null = null;
  private nextRequestId = 0n;
  private nextPublishAlias = 0n;
  private readonly publishedTracks = new Map<string, PublishedTrack>();
  private readonly pendingPublishes = new Map<string, Promise<void>>();
  private readonly subscriptionsByKey = new Map<string, Subscription>();
  private readonly subscriptionsByAlias = new Map<bigint, Subscription>();
  private readonly pendingSubscribes = new Map<string, { operation: Promise<void>; cancel: AbortController }>();
  private readonly pendingData: PendingData[] = [];
  private readonly messageListeners = new Set<MessageListener>();
  private readonly statusListeners = new Set<StatusListener>();

  constructor(options: MoqtSessionOptions) {
    this.url = options.url;
    this.serverCertificateHashes = options.serverCertificateHashes;
    this.authToken = encoder.encode(options.token ?? "");
  }

  get status(): ConnectionState {
    return this.state;
  }

  async connect(): Promise<void> {
    if (this.state === "connected") {
      return;
    }
    this.setStatus("connecting");
    try {
      await ensureWasm();
      this.detachTransport();
      this.nextRequestId = 0n;
      this.nextPublishAlias = 0n;
      await this.openTransport();
      await this.exchangeSetup();
      this.startIncomingDataLoop();
      this.setStatus("connected");
    } catch (error) {
      const transport = this.detachTransport();
      try {
        transport?.close();
      } catch {
        // ignore close errors while reporting the original failure
      }
      this.setStatus("error");
      throw error;
    }
  }

  async publishTrack(namespace: string, track: string): Promise<void> {
    const transport = this.requireConnected();
    const key = trackKey(namespace, track);
    if (this.publishedTracks.has(key)) {
      return Promise.resolve();
    }
    const pending = this.pendingPublishes.get(key);
    if (pending) {
      return pending;
    }
    // Reserve both IDs before any await so concurrent requests cannot reuse them.
    const alias = this.nextPublishAlias;
    this.nextPublishAlias += 1n;
    const requestId = this.nextRequestId;
    this.nextRequestId += 2n;
    let operation: Promise<void>;
    operation = this.openPublishTrack(
      transport,
      key,
      namespace,
      track,
      requestId,
      alias
    ).finally(() => {
      if (this.pendingPublishes.get(key) === operation) {
        this.pendingPublishes.delete(key);
      }
    });
    this.pendingPublishes.set(key, operation);
    return operation;
  }

  private async openPublishTrack(
    transport: WebTransport,
    key: string,
    namespace: string,
    track: string,
    requestId: bigint,
    alias: bigint
  ): Promise<void> {
    const stream = await transport.createBidirectionalStream();
    const writer = stream.writable.getWriter();
    const reader = new ControlFrameReader(stream.readable);
    try {
      await writer.write(
        moq.encode_publish(
          requestId,
          encoder.encode(namespace),
          encoder.encode(track),
          alias,
          this.authToken
        )
      );
      const response = await reader.next();
      if (response.kind === MSG_REQUEST_OK) {
        if (this.transport !== transport) {
          throw new Error("MOQT session closed while publishing track");
        }
        this.publishedTracks.set(key, {
          namespace,
          track,
          alias,
          writer,
          reader,
          nextGroupId: initialGroupId(),
        });
        return;
      }
      if (response.kind === MSG_REQUEST_ERROR) {
        throw new Error(
          `PUBLISH ${namespace}/${track} rejected (${decodeRequestError(response.payload)})`
        );
      }
      throw new Error(`unexpected PUBLISH response 0x${response.kind.toString(16)}`);
    } catch (error) {
      reader.cancel();
      await writer.abort().catch(() => {});
      throw error;
    }
  }

  async publish(namespace: string, track: string, text: string): Promise<void> {
    await this.publishBytes(namespace, track, encoder.encode(text));
  }

  async publishBytes(
    namespace: string,
    track: string,
    payload: Uint8Array
  ): Promise<void> {
    if (!(payload instanceof Uint8Array)) {
      throw new TypeError("publishBytes payload must be a Uint8Array");
    }
    const transport = this.requireConnected();
    await this.publishTrack(namespace, track);
    const published = this.publishedTracks.get(trackKey(namespace, track));
    if (!published) {
      throw new Error(`track ${namespace}/${track} is not published`);
    }
    const groupId = published.nextGroupId;
    published.nextGroupId += 1n;
    const bytes = moq.encode_object_stream(published.alias, groupId, payload);
    const stream = await transport.createUnidirectionalStream();
    const writer = stream.getWriter();
    try {
      await writer.write(bytes);
      await writer.close();
    } catch (error) {
      writer.releaseLock();
      throw error;
    }
  }

  async subscribe(namespace: string, track: string): Promise<void> {
    const transport = this.requireConnected();
    const key = trackKey(namespace, track);
    if (this.subscriptionsByKey.has(key)) {
      return Promise.resolve();
    }
    const pending = this.pendingSubscribes.get(key);
    if (pending) {
      return pending.operation;
    }
    const requestId = this.nextRequestId;
    this.nextRequestId += 2n;
    const cancel = new AbortController();
    const operation = this.openSubscription(
      transport,
      key,
      namespace,
      track,
      requestId,
      cancel.signal
    ).finally(() => {
      if (this.pendingSubscribes.get(key)?.operation === operation) {
        this.pendingSubscribes.delete(key);
      }
    });
    this.pendingSubscribes.set(key, { operation, cancel });
    return operation;
  }

  private async openSubscription(
    transport: WebTransport,
    key: string,
    namespace: string,
    track: string,
    requestId: bigint,
    signal: AbortSignal
  ): Promise<void> {
    const stream = await transport.createBidirectionalStream();
    const writer = stream.writable.getWriter();
    const reader = new ControlFrameReader(stream.readable);
    const abortStream = () => {
      reader.cancel();
      void writer.abort().catch(() => {});
    };
    signal.addEventListener("abort", abortStream);
    try {
      signal.throwIfAborted();
      await writer.write(
        moq.encode_subscribe(
          requestId,
          encoder.encode(namespace),
          encoder.encode(track),
          this.authToken
        )
      );
      const response = await reader.next();
      signal.throwIfAborted();
      if (response.kind === MSG_REQUEST_ERROR) {
        throw new Error(
          `SUBSCRIBE ${namespace}/${track} rejected (${decodeRequestError(response.payload)})`
        );
      }
      if (response.kind !== MSG_SUBSCRIBE_OK) {
        throw new Error(`unexpected SUBSCRIBE response 0x${response.kind.toString(16)}`);
      }
      if (this.transport !== transport) {
        throw new Error("MOQT session closed while subscribing");
      }
      const alias = moq.parse_subscribe_ok(response.payload);
      const subscription: Subscription = { namespace, track, alias, writer, reader };
      this.subscriptionsByKey.set(key, subscription);
      this.subscriptionsByAlias.set(alias, subscription);
      this.flushPendingData(alias);
    } catch (error) {
      reader.cancel();
      await writer.abort().catch(() => {});
      throw signal.aborted ? signal.reason : error;
    } finally {
      signal.removeEventListener("abort", abortStream);
    }
  }

  async unsubscribe(namespace: string, track: string): Promise<void> {
    const key = trackKey(namespace, track);
    const pending = this.pendingSubscribes.get(key);
    if (pending) {
      this.pendingSubscribes.delete(key);
      pending.cancel.abort(new Error("MOQT subscription cancelled"));
    }
    const subscription = this.subscriptionsByKey.get(key);
    if (!subscription) {
      return;
    }
    this.subscriptionsByKey.delete(key);
    this.subscriptionsByAlias.delete(subscription.alias);
    subscription.reader.cancel();
    try {
      await subscription.writer.close();
    } catch {
      // the transport may already be gone
    }
  }

  onMessage(listener: MessageListener): () => void {
    this.messageListeners.add(listener);
    return () => {
      this.messageListeners.delete(listener);
    };
  }

  onStatus(listener: StatusListener): () => void {
    this.statusListeners.add(listener);
    listener(this.state);
    return () => {
      this.statusListeners.delete(listener);
    };
  }

  close(): void {
    const transport = this.detachTransport();
    try {
      transport?.close();
    } catch {
      // ignore close errors
    }
    this.setStatus("disconnected");
  }

  private async openTransport(): Promise<void> {
    const options: WebTransportInit = { protocols: [SUBPROTOCOL] };
    if (this.serverCertificateHashes) {
      options.serverCertificateHashes = this.serverCertificateHashes;
    }
    const transport = new WebTransport(this.url, options);
    this.transport = transport;
    transport.closed.then(
      () => {
        if (this.transport === transport) {
          this.detachTransport();
          this.setStatus("disconnected");
        }
      },
      () => {
        if (this.transport === transport) {
          this.detachTransport();
          this.setStatus("error");
        }
      }
    );
    await transport.ready;
    const protocol = (transport as WebTransport & { protocol?: string }).protocol ?? "";
    if (protocol !== SUBPROTOCOL) {
      throw new Error(`expected ${SUBPROTOCOL} WebTransport subprotocol, got "${protocol}"`);
    }
  }

  private async exchangeSetup(): Promise<void> {
    const transport = this.requireTransport();
    const controlStream = await transport.createUnidirectionalStream();
    this.controlWriter = controlStream.getWriter();
    await this.controlWriter.write(
      moq.encode_setup(encoder.encode("/"), encoder.encode("localhost"))
    );

    // The relay opens its server control stream right after accepting SETUP.
    const incoming = transport.incomingUnidirectionalStreams.getReader();
    const first = await incoming.read();
    if (first.done) {
      throw new Error("server opened no unidirectional stream");
    }
    const serverControlReader = new ControlFrameReader(first.value);
    this.serverControlReader = serverControlReader;
    const serverSetup = await serverControlReader.next();
    if (serverSetup.kind !== MSG_SETUP) {
      throw new Error(`expected server SETUP, got 0x${serverSetup.kind.toString(16)}`);
    }
    this.incomingReader = incoming;
    this.readServerControlLoop(serverControlReader).catch((error) => {
      if (this.transport === transport) {
        this.failTransport(transport);
        console.error("MOQT server control stream failed:", error);
      }
    });
  }

  private async readServerControlLoop(reader: ControlFrameReader): Promise<void> {
    while (true) {
      const message = await reader.next();
      if (message.kind === MSG_GOAWAY) {
        this.setStatus("disconnected");
        return;
      }
    }
  }

  private startIncomingDataLoop(): void {
    const transport = this.requireTransport();
    const incoming = this.incomingReader;
    if (!incoming) {
      throw new Error("incoming stream reader missing");
    }
    this.acceptDataStreams(incoming, transport).catch((error) => {
      if (this.transport === transport) {
        this.failTransport(transport);
      }
      console.error("MOQT incoming stream loop failed:", error);
    });
  }

  private async acceptDataStreams(
    reader: ReadableStreamDefaultReader<ReadableStream>,
    transport: WebTransport
  ): Promise<void> {
    while (true) {
      const { value: stream, done } = await reader.read();
      if (done) {
        return;
      }
      this.handleDataStream(stream).catch((error) => {
        if (this.transport === transport) {
          console.error("MOQT data stream failed:", error);
        }
      });
    }
  }

  private async handleDataStream(stream: ReadableStream): Promise<void> {
    const bytes = await readStreamBytes(stream);
    const summary = moq.parse_data_stream(bytes);
    try {
      const alias = summary.track_alias();
      const groupId = summary.group_id();
      const payloads: Uint8Array[] = [];
      const count = summary.object_count();
      for (let index = 0; index < count; index++) {
        const payload = summary.payload(index);
        if (payload) {
          payloads.push(payload);
        }
      }
      if (payloads.length === 0) {
        return;
      }
      const subscription = this.subscriptionsByAlias.get(alias);
      if (subscription) {
        this.emitData(subscription, groupId, payloads);
      } else {
        this.rememberPendingData({ alias, groupId, payloads });
      }
    } finally {
      summary.free();
    }
  }

  private rememberPendingData(data: PendingData): void {
    if (this.pendingData.length >= 32) {
      this.pendingData.shift();
    }
    this.pendingData.push(data);
  }

  private flushPendingData(alias: bigint): void {
    const subscription = this.subscriptionsByAlias.get(alias);
    if (!subscription) {
      return;
    }
    const remaining: PendingData[] = [];
    for (const pending of this.pendingData) {
      if (pending.alias === alias) {
        this.emitData(subscription, pending.groupId, pending.payloads);
      } else {
        remaining.push(pending);
      }
    }
    this.pendingData.length = 0;
    this.pendingData.push(...remaining);
  }

  private emitData(
    subscription: Subscription,
    groupId: bigint,
    payloads: Uint8Array[]
  ): void {
    for (const payload of payloads) {
      const message: MoqumoquMessage = {
        namespace: subscription.namespace,
        track: subscription.track,
        text: decoder.decode(payload),
        bytes: payload,
        groupId,
      };
      for (const listener of this.messageListeners) {
        try {
          listener(message);
        } catch (error) {
          console.error("message listener failed:", error);
        }
      }
    }
  }

  private requireTransport(): WebTransport {
    if (!this.transport) {
      throw new Error("WebTransport is not connected");
    }
    return this.transport;
  }

  private requireConnected(): WebTransport {
    if (!this.transport || this.state !== "connected") {
      throw new Error("MOQT session is not connected");
    }
    return this.transport;
  }

  private failTransport(transport: WebTransport): void {
    if (this.transport !== transport) {
      return;
    }
    this.detachTransport();
    try {
      transport.close();
    } catch {
      // ignore close errors while reporting the failure
    }
    this.setStatus("error");
  }

  private detachTransport(): WebTransport | null {
    const transport = this.transport;
    this.transport = null;
    this.controlWriter = null;
    this.serverControlReader?.cancel();
    this.serverControlReader = null;
    this.incomingReader = null;
    for (const published of this.publishedTracks.values()) {
      published.reader.cancel();
    }
    for (const subscription of this.subscriptionsByKey.values()) {
      subscription.reader.cancel();
    }
    this.publishedTracks.clear();
    this.pendingPublishes.clear();
    this.subscriptionsByKey.clear();
    this.subscriptionsByAlias.clear();
    this.pendingSubscribes.clear();
    this.pendingData.length = 0;
    return transport;
  }

  private setStatus(state: ConnectionState): void {
    if (this.state === state) {
      return;
    }
    this.state = state;
    for (const listener of this.statusListeners) {
      try {
        listener(state);
      } catch (error) {
        console.error("status listener failed:", error);
      }
    }
  }
}

export async function connectMoqt(options: MoqtSessionOptions): Promise<MoqtSession> {
  const session = new MoqtSession(options);
  await session.connect();
  return session;
}
