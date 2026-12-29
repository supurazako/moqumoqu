import { existsSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

interface NativePublisher {
  publish(data: Uint8Array): Promise<string>;
  publishGroup(data: Uint8Array[]): Promise<string>;
}

interface NativeReceivedObject {
  groupId: string;
  objectId: string;
  payload: Uint8Array;
}

interface NativeSubscription {
  next(timeoutMs?: number): Promise<Uint8Array | null>;
  nextObject(timeoutMs?: number): Promise<NativeReceivedObject | null>;
  setForward(forward: boolean): Promise<void>;
}

interface NativeRelay {
  publishTrack(namespace: string, track: string): Promise<NativePublisher>;
  subscribe(namespace: string, track: string): Promise<NativeSubscription>;
  fetchGroup(
    namespace: string,
    track: string,
    groupId: string,
  ): Promise<NativeReceivedObject[]>;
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

export interface MoqtObject {
  groupId: number;
  objectId: number;
  data: Uint8Array;
}

function toSafeInteger(value: string, label: string): number {
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed)) {
    throw new Error(`${label} ${value} is outside the JavaScript safe integer range`);
  }
  return parsed;
}

function toBytes(data: Uint8Array | string): Buffer {
  return typeof data === "string" ? Buffer.from(data) : Buffer.from(data);
}

function toMoqtObject(object: NativeReceivedObject): MoqtObject {
  return {
    groupId: toSafeInteger(object.groupId, "group id"),
    objectId: toSafeInteger(object.objectId, "object id"),
    data: object.payload,
  };
}

export class Publisher {
  readonly #inner: NativePublisher;

  constructor(inner: NativePublisher) {
    this.#inner = inner;
  }

  async send(data: Uint8Array | string): Promise<number> {
    return toSafeInteger(await this.#inner.publish(toBytes(data)), "group id");
  }

  async sendGroup(messages: Array<Uint8Array | string>): Promise<number> {
    if (messages.length === 0) {
      throw new Error("sendGroup needs at least one message");
    }
    const groupId = await this.#inner.publishGroup(messages.map(toBytes));
    return toSafeInteger(groupId, "group id");
  }
}

export class Subscription {
  readonly #inner: NativeSubscription;
  readonly #fetchGroup: (groupId: number) => Promise<MoqtObject[]>;

  constructor(
    inner: NativeSubscription,
    fetchGroup: (groupId: number) => Promise<MoqtObject[]>,
  ) {
    this.#inner = inner;
    this.#fetchGroup = fetchGroup;
  }

  async next(timeoutMs?: number): Promise<Uint8Array | null> {
    return this.#inner.next(timeoutMs);
  }

  async nextObject(timeoutMs?: number): Promise<MoqtObject | null> {
    const object = await this.#inner.nextObject(timeoutMs);
    return object ? toMoqtObject(object) : null;
  }

  async fetchGroup(groupId: number): Promise<MoqtObject[]> {
    return this.#fetchGroup(groupId);
  }

  /** Stops the relay from forwarding live Objects (REQUEST_UPDATE FORWARD=0). */
  async pause(): Promise<void> {
    await this.#inner.setForward(false);
  }

  /** Resumes live forwarding (REQUEST_UPDATE FORWARD=1). */
  async resume(): Promise<void> {
    await this.#inner.setForward(true);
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
    return new Subscription(
      await this.#relay.subscribe(this.namespace, this.name),
      (groupId) => this.fetchGroup(groupId),
    );
  }

  async fetchGroup(groupId: number): Promise<MoqtObject[]> {
    if (!Number.isSafeInteger(groupId)) {
      throw new Error("group id must be a safe integer");
    }
    const objects = await this.#relay.fetchGroup(
      this.namespace,
      this.name,
      String(groupId),
    );
    return objects.map(toMoqtObject);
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
