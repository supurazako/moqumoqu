import { existsSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

interface NativePublisher {
  publish(data: Uint8Array): Promise<string>;
}

interface NativeSubscription {
  next(timeoutMs?: number): Promise<Uint8Array | null>;
}

interface NativeRelay {
  publishTrack(namespace: string, track: string): Promise<NativePublisher>;
  subscribe(namespace: string, track: string): Promise<NativeSubscription>;
}

interface NativeAddon {
  connect(
    relay: string,
    certPath: string,
    authToken?: string | null,
  ): Promise<NativeRelay>;
}

function loadNativeAddon(): NativeAddon {
  const require = createRequire(import.meta.url);
  const here = path.dirname(fileURLToPath(import.meta.url));
  const packageRoot = path.resolve(here, "..");
  const candidates = [
    process.env.MOQUMOQU_NODE,
    path.resolve(packageRoot, "moqumoqu-node.node"),
  ].filter((value): value is string => Boolean(value));
  for (const candidate of candidates) {
    if (existsSync(candidate)) {
      return require(candidate) as NativeAddon;
    }
  }
  throw new Error(
    `moqumoqu native addon not found. Tried: ${candidates.join(", ")}. ` +
      "Run `npm run build:native` or set MOQUMOQU_NODE.",
  );
}

const native = loadNativeAddon();

export interface ConnectOptions {
  /** Relay address as host:port. */
  relay: string;
  /** Path to the relay's DER certificate (pinned). */
  certPath: string;
  /** Optional bearer token for a managed relay. */
  token?: string;
}

export interface LocalConnectOptions {
  /** Relay address as host:port (default: MOQUMOQU_RELAY or 127.0.0.1:14600). */
  relay?: string;
  /** Path to the relay's DER certificate (default: MOQUMOQU_CERT_PATH). */
  certPath?: string;
  /** Optional bearer token (default: MOQUMOQU_AUTH_TOKEN). */
  token?: string;
}

export class Publisher {
  readonly #inner: NativePublisher;

  constructor(inner: NativePublisher) {
    this.#inner = inner;
  }

  async send(data: Uint8Array | string): Promise<string> {
    const bytes = typeof data === "string" ? Buffer.from(data) : Buffer.from(data);
    return this.#inner.publish(bytes);
  }
}

export class Subscription {
  readonly #inner: NativeSubscription;

  constructor(inner: NativeSubscription) {
    this.#inner = inner;
  }

  async next(timeoutMs?: number): Promise<Uint8Array | null> {
    return this.#inner.next(timeoutMs);
  }
}

export class Track {
  readonly namespace: string;
  readonly name: string;
  readonly #relay: NativeRelay;

  constructor(relay: NativeRelay, namespace: string, name: string) {
    this.#relay = relay;
    this.namespace = namespace;
    this.name = name;
  }

  async publish(): Promise<Publisher> {
    return new Publisher(await this.#relay.publishTrack(this.namespace, this.name));
  }

  async subscribe(): Promise<Subscription> {
    return new Subscription(await this.#relay.subscribe(this.namespace, this.name));
  }
}

export class Relay {
  readonly #inner: NativeRelay;

  constructor(inner: NativeRelay) {
    this.#inner = inner;
  }

  track(namespace: string, name: string): Track {
    return new Track(this.#inner, namespace, name);
  }
}

export async function connect(options: ConnectOptions): Promise<Relay> {
  return new Relay(
    await native.connect(options.relay, options.certPath, options.token),
  );
}

export async function connectLocal(options: LocalConnectOptions = {}): Promise<Relay> {
  const relay = options.relay ?? process.env.MOQUMOQU_RELAY ?? "127.0.0.1:14600";
  const certPath = options.certPath ?? process.env.MOQUMOQU_CERT_PATH;
  if (!certPath) {
    throw new Error(
      "connectLocal() needs a relay certificate path. Set MOQUMOQU_CERT_PATH or pass { certPath }.",
    );
  }
  const token = options.token ?? process.env.MOQUMOQU_AUTH_TOKEN;
  return connect({ relay, certPath, token });
}
