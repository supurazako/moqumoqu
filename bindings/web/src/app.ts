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

export interface MoqumoquOptions {
  /** WebTransport endpoint URL, for example `https://127.0.0.1:14435/`. */
  url: string | URL;
  /** Optional certificate hashes; loopback dev certs are discovered automatically. */
  serverCertificateHashes?: ServerCertificateHash[];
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

  constructor(
    session: MoqtSession,
    name: string,
    canPublish: boolean,
    canSubscribe: boolean
  ) {
    this.session = session;
    this.name = name;
    this.canPublish = canPublish;
    this.canSubscribe = canSubscribe;
    if (canSubscribe) {
      this.session.onMessage((message) => {
        if (message.namespace !== DEFAULT_NAMESPACE || message.track !== name) {
          return;
        }
        const channelMessage: ChannelMessage = {
          channel: name,
          text: message.text,
        };
        if (message.groupId !== undefined) {
          channelMessage.groupId = message.groupId;
        }
        for (const listener of this.listeners) {
          try {
            listener(channelMessage);
          } catch (error) {
            console.error("channel listener failed:", error);
          }
        }
      });
    }
  }

  onMessage(listener: ChannelListener): () => void {
    if (!this.canSubscribe) {
      throw new Error(`channel "${this.name}" was opened without subscribe`);
    }
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  async publish(text: string): Promise<void> {
    if (!this.canPublish) {
      throw new Error(`channel "${this.name}" was opened without publish`);
    }
    await this.session.publish(DEFAULT_NAMESPACE, this.name, text);
  }
}

/**
 * L0 app client: connect once, open channels, send and receive text.
 * Use `client.moqt` (or `connectMoqt`) when MOQT-level control is needed.
 */
export class MoqumoquClient {
  readonly moqt: MoqtSession;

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
    try {
      if (canPublish) {
        await this.moqt.publishTrack(DEFAULT_NAMESPACE, name);
      }
      if (canSubscribe) {
        await this.moqt.subscribe(DEFAULT_NAMESPACE, name);
      }
    } catch (error) {
      throw new Error(`could not open channel "${name}": ${errorMessage(error)}`, {
        cause: error,
      });
    }
    return new MoqumoquChannel(this.moqt, name, canPublish, canSubscribe);
  }

  onStatus(listener: StatusListener): () => void {
    return this.moqt.onStatus(listener);
  }

  close(): void {
    this.moqt.close();
  }
}

export async function connect(options: MoqumoquOptions): Promise<MoqumoquClient> {
  const serverCertificateHashes = await resolveServerCertificateHashes(options);
  const session = new MoqtSession({ url: options.url, serverCertificateHashes });
  await session.connect();
  return new MoqumoquClient(session);
}
