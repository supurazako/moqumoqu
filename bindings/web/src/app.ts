// L0 app API over the MOQT/WebTransport session.
//
// App code uses channels and messages; MOQT tracks, request IDs, aliases and
// transport details stay inside the L1 session.

import {
  MoqtSession,
  sha256CertificateHash,
  type ServerCertificateHash,
} from "./webtransport.js";
import type { ConnectionState, StatusListener } from "./types.js";

const DEFAULT_NAMESPACE = "moqumoqu";
const MAX_BUFFERED_CHANNEL_MESSAGES = 32;

export interface MoqumoquOptions {
  /** WebTransport endpoint URL, for example `https://127.0.0.1:14435/`. */
  url: string | URL;
  /** Optional certificate hashes; loopback dev certs are discovered automatically. */
  serverCertificateHashes?: ServerCertificateHash[];
  /** Optional bearer token for a relay using `--auth-file`. */
  token?: string;
}

export interface ChannelOptions {
  /** Advertise this channel so other clients can subscribe. Default true. */
  publish?: boolean;
  /** Listen for messages on this channel. Default true. */
  subscribe?: boolean;
}

export interface ChannelMessage {
  channel: string;
  text: string;
  /** Raw Object payload bytes when provided by the transport. */
  bytes?: Uint8Array;
  groupId?: bigint;
}

export type ChannelListener = (message: ChannelMessage) => void;

function isLoopbackHost(hostname: string): boolean {
  return (
    hostname === "localhost" ||
    hostname === "127.0.0.1" ||
    hostname === "::1" ||
    hostname === "[::1]"
  );
}

function pageBaseUrl(): URL | null {
  const documentBase = (globalThis as { document?: { baseURI?: string } }).document?.baseURI;
  if (documentBase) {
    return new URL(documentBase);
  }
  const locationHref = (globalThis as { location?: { href?: string } }).location?.href;
  if (locationHref) {
    return new URL(locationHref);
  }
  return null;
}

async function resolveServerCertificateHashes(
  options: MoqumoquOptions
): Promise<ServerCertificateHash[] | undefined> {
  if (options.serverCertificateHashes) {
    return options.serverCertificateHashes;
  }
  const page = pageBaseUrl();
  if (!page || !isLoopbackHost(page.hostname)) {
    return undefined;
  }
  const endpoint = new URL(options.url, page);
  if (!isLoopbackHost(endpoint.hostname)) {
    return undefined;
  }
  if (typeof fetch !== "function") {
    return undefined;
  }
  try {
    // Local dev stacks serve the ephemeral WebTransport cert next to the page.
    // This is only trusted for loopback endpoints.
    const response = await fetch(new URL("./cert.der", page), {
      credentials: "same-origin",
    });
    if (!response.ok) {
      return undefined;
    }
    const hash = await sha256CertificateHash(await response.arrayBuffer());
    return [{ algorithm: "sha-256", value: hash }];
  } catch {
    return undefined;
  }
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** One open L0 channel. */
export class MoqumoquChannel {
  readonly name: string;
  private readonly session: MoqtSession;
  private readonly canPublish: boolean;
  private readonly canSubscribe: boolean;
  private readonly listeners = new Set<ChannelListener>();
  private readonly bufferedMessages: ChannelMessage[] = [];
  private buffering = true;
  private closed = false;
  private stopListening: (() => void) | null = null;
  private readonly onClose: (() => void | Promise<void>) | null;

  constructor(
    session: MoqtSession,
    name: string,
    canPublish: boolean,
    canSubscribe: boolean,
    onClose?: () => void | Promise<void>
  ) {
    this.session = session;
    this.name = name;
    this.canPublish = canPublish;
    this.canSubscribe = canSubscribe;
    this.onClose = onClose ?? null;
    if (canSubscribe) {
      this.stopListening = this.session.onMessage((message) => {
        if (
          this.closed ||
          message.namespace !== DEFAULT_NAMESPACE ||
          message.track !== name
        ) {
          return;
        }
        const channelMessage: ChannelMessage = {
          channel: name,
          text: message.text,
        };
        if (message.bytes !== undefined) {
          channelMessage.bytes = message.bytes;
        }
        if (message.groupId !== undefined) {
          channelMessage.groupId = message.groupId;
        }
        this.receive(channelMessage);
      });
    }
  }

  /**
   * Receive messages from this channel. Messages that arrived before the first
   * listener are replayed (up to the 32 most recent) to that listener.
   */
  onMessage(listener: ChannelListener): () => void {
    if (this.closed) {
      throw new Error(`channel "${this.name}" is closed`);
    }
    if (!this.canSubscribe) {
      throw new Error(`channel "${this.name}" was opened without subscribe`);
    }
    this.listeners.add(listener);
    if (this.buffering) {
      this.buffering = false;
      const buffered = this.bufferedMessages.splice(0);
      for (const message of buffered) {
        if (this.closed || !this.listeners.has(listener)) {
          break;
        }
        this.deliver(listener, message);
      }
    }
    return () => {
      this.listeners.delete(listener);
    };
  }

  async publish(text: string): Promise<void> {
    if (this.closed) {
      throw new Error(`channel "${this.name}" is closed`);
    }
    if (!this.canPublish) {
      throw new Error(`channel "${this.name}" was opened without publish`);
    }
    await this.session.publish(DEFAULT_NAMESPACE, this.name, text);
  }

  async publishBytes(payload: Uint8Array): Promise<void> {
    if (this.closed) {
      throw new Error(`channel "${this.name}" is closed`);
    }
    if (!this.canPublish) {
      throw new Error(`channel "${this.name}" was opened without publish`);
    }
    await this.session.publishBytes(DEFAULT_NAMESPACE, this.name, payload);
  }

  /**
   * Detach this channel's listener and release its share of the underlying
   * subscription. Other open channels are unaffected; the track subscription
   * is cancelled when the last subscribed channel for that name closes.
   */
  close(): void {
    if (this.closed) {
      return;
    }
    this.closed = true;
    this.listeners.clear();
    this.bufferedMessages.length = 0;
    this.stopListening?.();
    this.stopListening = null;
    try {
      const result = this.onClose?.();
      if (result) {
        void result.catch((error) => {
          console.error("channel close failed:", error);
        });
      }
    } catch (error) {
      console.error("channel close failed:", error);
    }
  }

  private receive(message: ChannelMessage): void {
    if (this.buffering) {
      if (this.bufferedMessages.length >= MAX_BUFFERED_CHANNEL_MESSAGES) {
        this.bufferedMessages.shift();
      }
      this.bufferedMessages.push(message);
      return;
    }
    this.emit(message);
  }

  private emit(message: ChannelMessage): void {
    for (const listener of this.listeners) {
      this.deliver(listener, message);
    }
  }

  private deliver(listener: ChannelListener, message: ChannelMessage): void {
    try {
      listener(message);
    } catch (error) {
      console.error("channel listener failed:", error);
    }
  }
}

/**
 * L0 app client: connect once, open channels, send and receive text or raw
 * binary payloads. Use `client.moqt` (or `connectMoqt`) when MOQT-level control
 * is needed.
 */
export class MoqumoquClient {
  readonly moqt: MoqtSession;
  private readonly subscriptionCounts = new Map<string, number>();
  private readonly channels = new Set<MoqumoquChannel>();

  constructor(moqt: MoqtSession) {
    this.moqt = moqt;
  }

  get status(): ConnectionState {
    return this.moqt.status;
  }

  /**
   * Open a channel. By default it both publishes and subscribes so any tab or
   * device using the same channel can exchange messages.
   */
  async channel(name: string, options: ChannelOptions = {}): Promise<MoqumoquChannel> {
    if (!name) {
      throw new Error("channel name must not be empty");
    }
    const canPublish = options.publish !== false;
    const canSubscribe = options.subscribe !== false;
    if (!canPublish && !canSubscribe) {
      throw new Error("channel must enable publish and/or subscribe");
    }
    const channel = new MoqumoquChannel(
      this.moqt,
      name,
      canPublish,
      canSubscribe,
      () => {
        this.channels.delete(channel);
        if (canSubscribe) {
          return this.releaseSubscription(name);
        }
        return undefined;
      }
    );
    this.channels.add(channel);
    if (canSubscribe) {
      this.subscriptionCounts.set(
        name,
        (this.subscriptionCounts.get(name) ?? 0) + 1
      );
    }
    try {
      if (canPublish) {
        await this.moqt.publishTrack(DEFAULT_NAMESPACE, name);
      }
      if (canSubscribe) {
        await this.moqt.subscribe(DEFAULT_NAMESPACE, name);
      }
    } catch (error) {
      channel.close();
      throw new Error(`could not open channel "${name}": ${errorMessage(error)}`, {
        cause: error,
      });
    }
    return channel;
  }

  onStatus(listener: StatusListener): () => void {
    return this.moqt.onStatus(listener);
  }

  /** Close the connection and all channels opened by this client. */
  close(): void {
    this.moqt.close();
    for (const channel of [...this.channels]) {
      channel.close();
    }
    this.channels.clear();
    this.subscriptionCounts.clear();
  }

  private releaseSubscription(name: string): Promise<void> | undefined {
    const count = this.subscriptionCounts.get(name) ?? 0;
    if (count > 1) {
      this.subscriptionCounts.set(name, count - 1);
      return undefined;
    }
    this.subscriptionCounts.delete(name);
    if (count === 0) {
      return undefined;
    }
    return this.moqt.unsubscribe(DEFAULT_NAMESPACE, name);
  }
}

export async function connect(options: MoqumoquOptions): Promise<MoqumoquClient> {
  const serverCertificateHashes = await resolveServerCertificateHashes(options);
  const session = new MoqtSession({
    url: options.url,
    serverCertificateHashes,
    token: options.token,
  });
  await session.connect();
  return new MoqumoquClient(session);
}
