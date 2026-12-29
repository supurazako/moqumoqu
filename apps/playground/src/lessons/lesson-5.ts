import { randomBytes } from "node:crypto";
import { spawn, type ChildProcess } from "node:child_process";
import { rmSync } from "node:fs";
import { chmod, mkdir, writeFile } from "node:fs/promises";
import type { IncomingMessage, ServerResponse } from "node:http";
import path from "node:path";

import {
  connect,
  type Publisher,
  type Relay,
  type Subscription,
} from "../../../../bindings/node/dist/index.js";
import { frameImage, makeFrameSvg } from "../frames.js";
import { readJsonBody, sendError, sendJson } from "../http.js";
import type { Lesson } from "../lesson.js";
import {
  connectWithRetry,
  playgroundRoot,
  relayBin,
} from "../playground.js";

const NAMESPACE = "moqumoqu";
const TRACK = "secure";
const HISTORY_LIMIT = 20;

interface FrameRecord {
  groupId: number;
  groupLabel: number;
  image: string;
}

interface FrameDelivery {
  groupId: number;
  groupLabel: number;
  objectId: number;
  image: string;
}

type AuthAttempt = { ok: true } | { ok: false; error: string };

function describeAuthError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  const rejected = message.match(/request rejected \(0x1\): (.+)$/);
  if (rejected) {
    return `UNAUTHORIZED — ${rejected[1]}`;
  }
  return message;
}

export class Lesson5 implements Lesson {
  readonly path = "/lesson/5";
  readonly apiPrefix = "/api/lessons/5";
  readonly page = "lesson-5.html";

  readonly #relayAddress: string;
  #relayProcess: ChildProcess | null = null;
  #certPath = "";
  #policyPath = "";
  #publishToken = "";
  #subscribeToken = "";
  #publisherRelay: Relay | null = null;
  #publisher: Publisher | null = null;
  #subscriberRelay: Relay | null = null;
  #subscription: Subscription | null = null;
  #clients = new Set<ServerResponse>();
  #started: Promise<void> | null = null;
  #nextFrame = 0;
  #framesPublished = 0;
  #received = 0;
  #lastFrame: FrameRecord | null = null;
  #history: FrameDelivery[] = [];
  #groupLabels = new Map<number, number>();

  constructor() {
    const port = process.env.PLAYGROUND_AUTH_RELAY_PORT ?? "14601";
    this.#relayAddress = `127.0.0.1:${port}`;
  }

  ensureStarted(): Promise<void> {
    if (!this.#started) {
      this.#started = this.#start();
    }
    return this.#started;
  }

  async #start(): Promise<void> {
    const runtimeDir = path.resolve(playgroundRoot, ".runtime");
    const identityDir = path.resolve(runtimeDir, "lesson-5-relay-identity");
    this.#certPath = path.resolve(identityDir, "relay-cert.der");
    this.#policyPath = path.resolve(runtimeDir, "lesson-5-auth-policy.txt");
    await mkdir(identityDir, { recursive: true });
    this.#publishToken = randomBytes(24).toString("hex");
    this.#subscribeToken = randomBytes(24).toString("hex");
    const policy = [
      `demo-publisher ${this.#publishToken} publish ${NAMESPACE} ${TRACK}`,
      `demo-subscriber ${this.#subscribeToken} subscribe ${NAMESPACE} ${TRACK}`,
      "",
    ].join("\n");
    await writeFile(this.#policyPath, policy, { mode: 0o600 });
    await chmod(this.#policyPath, 0o600);

    try {
      this.#relayProcess = spawn(
        relayBin,
        [
          "--bind",
          this.#relayAddress,
          "--identity-dir",
          identityDir,
          "--auth-file",
          this.#policyPath,
          "--no-cert-http",
        ],
        {
          stdio: ["ignore", "ignore", "inherit"],
          env: { ...process.env, RUST_LOG: process.env.RUST_LOG ?? "warn" },
        },
      );
      this.#publisherRelay = await connectWithRetry(() =>
        connect({
          relay: this.#relayAddress,
          certPath: this.#certPath,
          token: this.#publishToken,
        }),
      );
      const track = this.#publisherRelay.track(NAMESPACE, TRACK);
      this.#publisher = await track.publish();
    } catch (error) {
      this.stop();
      throw error;
    }
  }

  #groupLabel(groupId: number): number {
    let label = this.#groupLabels.get(groupId);
    if (label === undefined) {
      label = this.#groupLabels.size + 1;
      this.#groupLabels.set(groupId, label);
    }
    return label;
  }

  async #publishFrame(): Promise<FrameRecord> {
    if (!this.#publisher) {
      throw new Error("relay not connected");
    }
    const seq = this.#nextFrame + 1;
    const payload = Buffer.from(makeFrameSvg(seq));
    const groupId = await this.#publisher.send(payload);
    this.#nextFrame = seq;
    const groupLabel = this.#groupLabel(groupId);
    const frame: FrameRecord = {
      groupId,
      groupLabel,
      image: frameImage(payload),
    };
    this.#lastFrame = frame;
    this.#framesPublished += 1;
    this.#broadcast({
      type: "published",
      ...frame,
      framesPublished: this.#framesPublished,
      received: this.#received,
    });
    return frame;
  }

  async #receiveLoop(): Promise<void> {
    const subscription = this.#subscription;
    while (this.#subscription === subscription && subscription) {
      try {
        const payload = await subscription.nextObject(1000);
        if (!payload) continue;
        this.#received += 1;
        const groupLabel = this.#groupLabel(payload.groupId);
        const image = frameImage(payload.data);
        let entry = this.#history.find(
          (item) => item.groupId === payload.groupId && item.objectId === payload.objectId,
        );
        if (!entry) {
          entry = {
            groupId: payload.groupId,
            groupLabel,
            objectId: payload.objectId,
            image,
          };
          this.#history.push(entry);
          this.#history.sort(
            (a, b) => a.groupId - b.groupId || a.objectId - b.objectId,
          );
          if (this.#history.length > HISTORY_LIMIT) {
            this.#history.shift();
          }
        }
        this.#broadcast({
          type: "received",
          ...entry,
          received: this.#received,
        });
      } catch (error) {
        console.error("lesson 5 receive failed:", error);
        await new Promise((resolve) => setTimeout(resolve, 500));
      }
    }
  }

  async #subscribeWithToken(): Promise<AuthAttempt> {
    if (this.#subscription) {
      return { ok: true };
    }
    const relay = await connect({
      relay: this.#relayAddress,
      certPath: this.#certPath,
      token: this.#subscribeToken,
    });
    const track = relay.track(NAMESPACE, TRACK);
    const subscription = await track.subscribe();
    this.#subscriberRelay = relay;
    this.#subscription = subscription;
    void this.#receiveLoop();
    this.#broadcast({ type: "subscribed", subscribed: true });
    return { ok: true };
  }

  async #trySubscribeWithoutToken(): Promise<AuthAttempt> {
    try {
      const relay = await connect({
        relay: this.#relayAddress,
        certPath: this.#certPath,
      });
      const track = relay.track(NAMESPACE, TRACK);
      await track.subscribe();
      return { ok: false, error: "Unexpectedly accepted without a token" };
    } catch (error) {
      return { ok: false, error: describeAuthError(error) };
    }
  }

  async #tryPublishWithSubscribeToken(): Promise<AuthAttempt> {
    try {
      const relay = await connect({
        relay: this.#relayAddress,
        certPath: this.#certPath,
        token: this.#subscribeToken,
      });
      const track = relay.track(NAMESPACE, TRACK);
      await track.publish();
      return { ok: false, error: "Unexpectedly accepted with the wrong scope" };
    } catch (error) {
      return { ok: false, error: describeAuthError(error) };
    }
  }

  #broadcast(message: unknown): void {
    const data = `data: ${JSON.stringify(message)}\n\n`;
    for (const client of this.#clients) {
      client.write(data);
    }
  }

  #status(): unknown {
    return {
      type: "status",
      relay: this.#relayAddress,
      connected: this.#publisher !== null,
      subscribed: this.#subscription !== null,
      framesPublished: this.#framesPublished,
      received: this.#received,
      lastFrame: this.#lastFrame ? { ...this.#lastFrame } : null,
      history: this.#history.map((entry) => ({ ...entry })),
    };
  }

  async handleApi(
    request: IncomingMessage,
    response: ServerResponse,
    pathname: string,
  ): Promise<boolean> {
    if (request.method === "GET" && pathname === `${this.apiPrefix}/events`) {
      response.writeHead(200, {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-store",
        Connection: "keep-alive",
      });
      response.write(`data: ${JSON.stringify(this.#status())}\n\n`);
      this.#clients.add(response);
      request.on("close", () => this.#clients.delete(response));
      return true;
    }

    if (request.method === "POST" && pathname === `${this.apiPrefix}/subscribe`) {
      let value: { mode?: unknown };
      try {
        value = (await readJsonBody(request)) as { mode?: unknown };
      } catch (error) {
        sendError(response, 400, error instanceof Error ? error.message : String(error));
        return true;
      }
      if (value.mode === "anonymous") {
        sendJson(response, 200, await this.#trySubscribeWithoutToken());
        return true;
      }
      if (value.mode === "subscribe-token") {
        try {
          sendJson(response, 200, await this.#subscribeWithToken());
        } catch (error) {
          sendError(response, 500, error instanceof Error ? error.message : String(error));
        }
        return true;
      }
      sendError(response, 400, "mode must be anonymous or subscribe-token");
      return true;
    }

    if (request.method === "POST" && pathname === `${this.apiPrefix}/publish`) {
      let value: { mode?: unknown };
      try {
        value = (await readJsonBody(request)) as { mode?: unknown };
      } catch (error) {
        sendError(response, 400, error instanceof Error ? error.message : String(error));
        return true;
      }
      if (value.mode === "subscribe-token") {
        sendJson(response, 200, await this.#tryPublishWithSubscribeToken());
        return true;
      }
      if (value.mode === "publish-token") {
        try {
          const frame = await this.#publishFrame();
          sendJson(response, 200, {
            ok: true,
            groupId: frame.groupId,
            groupLabel: frame.groupLabel,
          });
        } catch (error) {
          sendError(response, 500, error instanceof Error ? error.message : String(error));
        }
        return true;
      }
      sendError(response, 400, "mode must be subscribe-token or publish-token");
      return true;
    }

    return false;
  }

  stop(): void {
    this.#subscription = null;
    this.#subscriberRelay = null;
    this.#publisher = null;
    this.#publisherRelay = null;
    this.#clients.clear();
    this.#relayProcess?.kill();
    this.#relayProcess = null;
    if (this.#policyPath) {
      rmSync(this.#policyPath, { force: true });
      this.#policyPath = "";
    }
  }
}
