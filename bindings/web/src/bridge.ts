// Legacy JSON-over-WebSocket adapter for the vpl-bridge compatibility path.
//
// This module is kept for existing VPL/UIFlow-style setups. New browser apps
// should use `connect` from the package entry point (WebTransport + MOQT).

import type {
  ConnectionState,
  MessageListener,
  MoqumoquMessage,
  StatusListener,
} from "./types.js";

export interface BridgeClientOptions {
  /** WebSocket bridge URL. Defaults to ws(s)://<page-host>:9001/ or ws://127.0.0.1:9001/. */
  url?: string;
  /** Optional bridge token, appended as ?token=... when url already has no token. */
  token?: string;
  /** Reconnect automatically after a dropped connection. Default true. */
  reconnect?: boolean;
  /** Delay between reconnect attempts in milliseconds. Default 2000. */
  reconnectDelayMs?: number;
  /** Per-request timeout in milliseconds. Default 5000. */
  requestTimeoutMs?: number;
}

export interface PublishAck {
  type: "ack";
  action?: string;
  namespace?: string;
  track?: string;
  group?: number;
  bytes?: number;
}

interface PendingRequest {
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
  timer: number;
}

interface BridgeFrame {
  type?: string;
  namespace?: unknown;
  track?: unknown;
  text?: unknown;
  error?: unknown;
}

function defaultBridgeUrl(): string {
  const location = (globalThis as { location?: Location }).location;
  if (!location) {
    return "ws://127.0.0.1:9001/";
  }
  const protocol = location.protocol === "https:" ? "wss:" : "ws:";
  return protocol + "//" + location.hostname + ":9001/";
}

function withToken(url: string, token?: string): string {
  if (!token) {
    return url;
  }
  try {
    const parsed = new URL(url);
    if (!parsed.searchParams.has("token")) {
      parsed.searchParams.set("token", token);
    }
    return parsed.toString();
  } catch {
    const separator = url.includes("?") ? "&" : "?";
    return url + separator + "token=" + encodeURIComponent(token);
  }
}

function subscriptionKey(namespace: string, track: string): string {
  return namespace + "\u0000" + track;
}

/** Client for the legacy `vpl-bridge` JSON WebSocket protocol. */
export class BridgeClient {
  private readonly url: string;
  private readonly reconnect: boolean;
  private readonly reconnectDelayMs: number;
  private readonly requestTimeoutMs: number;
  private socket: WebSocket | null = null;
  private state: ConnectionState = "disconnected";
  private pending: PendingRequest | null = null;
  private commandQueue: Promise<void> = Promise.resolve();
  private connecting: Promise<void> | null = null;
  private reconnectTimer: number | null = null;
  private closedByUser = false;
  private readonly subscriptions = new Map<string, { namespace: string; track: string }>();
  private readonly messageListeners = new Set<MessageListener>();
  private readonly statusListeners = new Set<StatusListener>();

  constructor(options: BridgeClientOptions = {}) {
    this.url = withToken(options.url || defaultBridgeUrl(), options.token);
    this.reconnect = options.reconnect !== false;
    this.reconnectDelayMs = options.reconnectDelayMs ?? 2000;
    this.requestTimeoutMs = options.requestTimeoutMs ?? 5000;
  }

  get status(): ConnectionState {
    return this.state;
  }

  get bridgeUrl(): string {
    try {
      const parsed = new URL(this.url);
      parsed.searchParams.delete("token");
      return parsed.toString();
    } catch {
      return this.url;
    }
  }

  async connect(): Promise<void> {
    if (this.socket && this.socket.readyState === WebSocket.OPEN) {
      return;
    }
    if (this.connecting) {
      return this.connecting;
    }
    this.closedByUser = false;
    this.clearReconnectTimer();
    this.setStatus("connecting");
    this.connecting = new Promise<void>((resolve, reject) => {
      let settled = false;
      const ws = new WebSocket(this.url);
      this.socket = ws;
      const timer = setTimeout(() => {
        if (settled) {
          return;
        }
        settled = true;
        this.connecting = null;
        this.setStatus("error");
        try {
          ws.close();
        } catch {
          // ignore close errors
        }
        reject(new Error("bridge connection timed out"));
      }, this.requestTimeoutMs);

      ws.onopen = () => {
        if (settled) {
          return;
        }
        settled = true;
        clearTimeout(timer);
        this.connecting = null;
        this.setStatus("connected");
        resolve();
        this.resubscribe().catch(() => {});
      };
      ws.onerror = () => {
        this.setStatus("error");
        if (settled) {
          return;
        }
        settled = true;
        clearTimeout(timer);
        this.connecting = null;
        reject(new Error("bridge connection failed"));
      };
      ws.onclose = () => {
        if (this.socket === ws) {
          this.socket = null;
        }
        if (this.pending) {
          const pending = this.pending;
          this.pending = null;
          clearTimeout(pending.timer);
          pending.reject(new Error("bridge connection closed"));
        }
        if (this.closedByUser) {
          this.setStatus("disconnected");
          return;
        }
        this.setStatus("disconnected");
        if (this.reconnect) {
          this.scheduleReconnect();
        }
      };
      ws.onmessage = (event) => this.handleSocketMessage(String(event.data));
    });
    return this.connecting;
  }

  close(): void {
    this.closedByUser = true;
    this.clearReconnectTimer();
    this.subscriptions.clear();
    if (this.pending) {
      const pending = this.pending;
      this.pending = null;
      clearTimeout(pending.timer);
      pending.reject(new Error("client closed"));
    }
    if (this.socket) {
      this.socket.close();
      this.socket = null;
    }
    this.connecting = null;
    this.setStatus("disconnected");
  }

  async publish(namespace: string, track: string, text: string): Promise<PublishAck> {
    const response = await this.request({ type: "publish", namespace, track, text });
    return response as PublishAck;
  }

  async subscribe(namespace: string, track: string): Promise<void> {
    await this.request({ type: "subscribe", namespace, track });
    this.subscriptions.set(subscriptionKey(namespace, track), { namespace, track });
  }

  async unsubscribe(namespace: string, track: string): Promise<void> {
    await this.request({ type: "unsubscribe", namespace, track });
    this.subscriptions.delete(subscriptionKey(namespace, track));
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

  private clearReconnectTimer(): void {
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private scheduleReconnect(): void {
    if (this.reconnectTimer !== null) {
      return;
    }
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      if (!this.closedByUser) {
        this.connect().catch(() => {});
      }
    }, this.reconnectDelayMs);
  }

  private async resubscribe(): Promise<void> {
    for (const subscription of this.subscriptions.values()) {
      await this.request({
        type: "subscribe",
        namespace: subscription.namespace,
        track: subscription.track,
      });
    }
  }

  private request(payload: Record<string, unknown>): Promise<unknown> {
    const task = this.commandQueue.then(
      () =>
        new Promise<unknown>((resolve, reject) => {
          const ws = this.socket;
          if (!ws || ws.readyState !== WebSocket.OPEN) {
            reject(new Error("bridge is not connected"));
            return;
          }
          const timer = setTimeout(() => {
            if (this.pending && this.pending.reject === reject) {
              this.pending = null;
            }
            reject(new Error("bridge request timed out"));
          }, this.requestTimeoutMs);
          this.pending = { resolve, reject, timer };
          ws.send(JSON.stringify(payload));
        })
    );
    this.commandQueue = task.then(
      () => undefined,
      () => undefined
    );
    return task;
  }

  private handleSocketMessage(text: string): void {
    let data: BridgeFrame;
    try {
      data = JSON.parse(text) as BridgeFrame;
    } catch {
      return;
    }
    if (data.type === "message") {
      const message: MoqumoquMessage = {
        namespace: String(data.namespace ?? ""),
        track: String(data.track ?? ""),
        text: String(data.text ?? ""),
      };
      for (const listener of this.messageListeners) {
        try {
          listener(message);
        } catch (error) {
          console.error("message listener failed:", error);
        }
      }
      return;
    }
    if (data.type === "ack" || data.type === "error") {
      const pending = this.pending;
      if (!pending) {
        if (data.type === "error") {
          console.error("bridge error:", String(data.error ?? "unknown error"));
        }
        return;
      }
      this.pending = null;
      clearTimeout(pending.timer);
      if (data.type === "error") {
        pending.reject(new Error(String(data.error ?? "bridge error")));
      } else {
        pending.resolve(data);
      }
    }
  }
}

export async function connectBridge(options: BridgeClientOptions = {}): Promise<BridgeClient> {
  const client = new BridgeClient(options);
  await client.connect();
  return client;
}
