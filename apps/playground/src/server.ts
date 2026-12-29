import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { mkdir } from "node:fs/promises";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  connectLocal,
  type Publisher,
  type Relay,
  type Subscription,
} from "../../../bindings/node/dist/index.js";

const SUBSCRIBERS = ["A", "B"] as const;
const HTTP_BIND = process.env.PLAYGROUND_HTTP_BIND ?? "127.0.0.1:8090";
const MAX_MESSAGE_BYTES = 200;
const HISTORY_LIMIT = 20;

type SubscriberId = (typeof SUBSCRIBERS)[number];

interface DeliveryEntry {
  id: number;
  text: string;
  deliveredTo: SubscriberId[];
}

const here = path.dirname(fileURLToPath(import.meta.url));
const playgroundRoot = path.resolve(here, "..");
const repoRoot = path.resolve(playgroundRoot, "..", "..");
const publicRoot = path.resolve(playgroundRoot, "public");
const identityDir = path.resolve(playgroundRoot, ".runtime", "relay-identity");
const relayBin = process.env.RELAY_BIN ?? path.resolve(repoRoot, "target", "debug", "relay");
const relayPort = process.env.PLAYGROUND_RELAY_PORT ?? "14600";
const relayAddress = `127.0.0.1:${relayPort}`;
const certPath = path.resolve(identityDir, "relay-cert.der");

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

class Playground {
  relay: ChildProcess | null = null;
  publisher: Publisher | null = null;
  subscriptions: Partial<Record<SubscriberId, Subscription>> = {};
  clients = new Set<http.ServerResponse>();
  published = 0;
  received: Record<SubscriberId, number> = { A: 0, B: 0 };
  history: DeliveryEntry[] = [];

  async startRelay(): Promise<void> {
    if (!existsSync(relayBin)) {
      throw new Error(`relay binary not found: ${relayBin}. Run cargo build -p relay.`);
    }
    await mkdir(identityDir, { recursive: true });
    this.relay = spawn(
      relayBin,
      ["--bind", relayAddress, "--identity-dir", identityDir],
      {
        stdio: ["ignore", "ignore", "inherit"],
        env: { ...process.env, RUST_LOG: process.env.RUST_LOG ?? "warn" },
      },
    );
  }

  async startMoqt(): Promise<void> {
    process.env.MOQUMOQU_RELAY = relayAddress;
    process.env.MOQUMOQU_CERT_PATH = certPath;

    let relay: Relay | null = null;
    let lastError: unknown = null;
    for (let attempt = 0; attempt < 50; attempt++) {
      try {
        relay = await connectLocal();
        break;
      } catch (error) {
        lastError = error;
        await delay(100);
      }
    }
    if (!relay) {
      throw lastError instanceof Error ? lastError : new Error(String(lastError));
    }

    const track = relay.track("demo", "chat");
    this.publisher = await track.publish();
    this.subscriptions.A = await track.subscribe();
    this.subscriptions.B = await track.subscribe();
    for (const id of SUBSCRIBERS) {
      void this.receiveLoop(id);
    }
  }

  async publish(text: string): Promise<void> {
    if (!this.publisher) {
      throw new Error("relay not connected");
    }
    this.published += 1;
    const entry: DeliveryEntry = {
      id: this.published,
      text,
      deliveredTo: [],
    };
    this.history.push(entry);
    if (this.history.length > HISTORY_LIMIT) {
      this.history.shift();
    }
    try {
      const group = await this.publisher.send(text);
      this.broadcast({
        type: "published",
        id: entry.id,
        text,
        group,
        published: this.published,
        received: { ...this.received },
        deliveredTo: [...entry.deliveredTo],
      });
    } catch (error) {
      this.history = this.history.filter((item) => item !== entry);
      this.published -= 1;
      throw error;
    }
  }

  async receiveLoop(id: SubscriberId): Promise<void> {
    const subscription = this.subscriptions[id];
    while (this.subscriptions[id] === subscription && subscription) {
      try {
        const payload = await subscription.next(1000);
        if (!payload) continue;
        const text = Buffer.from(payload).toString("utf8");
        this.received[id] += 1;
        const entry = this.history.find(
          (item) => item.text === text && !item.deliveredTo.includes(id),
        );
        if (entry) {
          entry.deliveredTo.push(id);
        }
        this.broadcast({
          type: "received",
          id: entry?.id ?? null,
          subscriber: id,
          text,
          deliveredTo: entry ? [...entry.deliveredTo] : [],
          received: { ...this.received },
        });
      } catch (error) {
        console.error(`receive ${id} failed:`, error);
        await delay(500);
      }
    }
  }

  broadcast(message: unknown): void {
    const data = `data: ${JSON.stringify(message)}\n\n`;
    for (const client of this.clients) {
      client.write(data);
    }
  }

  status(): unknown {
    return {
      type: "status",
      relay: relayAddress,
      connected: this.publisher !== null,
      published: this.published,
      received: { ...this.received },
      history: this.history.map((entry) => ({
        ...entry,
        deliveredTo: [...entry.deliveredTo],
      })),
    };
  }

  stop(): void {
    this.subscriptions = {};
    this.relay?.kill();
  }
}

const playground = new Playground();
const server = http.createServer((request, response) => {
  const url = new URL(request.url ?? "/", "http://localhost");
  if (request.method === "GET" && url.pathname === "/") {
    response.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
    response.end(staticFile(path.join(publicRoot, "index.html")));
    return;
  }
  if (request.method === "GET" && url.pathname === "/client.js") {
    response.writeHead(200, { "Content-Type": "text/javascript; charset=utf-8" });
    response.end(staticFile(path.join(publicRoot, "client.js")));
    return;
  }
  if (request.method === "GET" && url.pathname === "/events") {
    response.writeHead(200, {
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-store",
      Connection: "keep-alive",
    });
    response.write(`data: ${JSON.stringify(playground.status())}\n\n`);
    playground.clients.add(response);
    request.on("close", () => playground.clients.delete(response));
    return;
  }
  if (request.method === "POST" && url.pathname === "/api/publish") {
    let body = "";
    request.on("data", (chunk) => {
      body += chunk;
      if (body.length > 4096) request.destroy();
    });
    request.on("end", () => {
      void (async () => {
        try {
          const value = JSON.parse(body || "{}") as { text?: unknown };
          if (typeof value.text !== "string") {
            response.writeHead(400, { "Content-Type": "application/json" });
            response.end(JSON.stringify({ ok: false, error: "text must be a string" }));
            return;
          }
          const text = value.text.trim();
          if (!text || Buffer.byteLength(text) > MAX_MESSAGE_BYTES) {
            response.writeHead(400, { "Content-Type": "application/json" });
            response.end(
              JSON.stringify({
                ok: false,
                error: `text must be 1-${MAX_MESSAGE_BYTES} bytes`,
              }),
            );
            return;
          }
          await playground.publish(text);
          response.writeHead(200, { "Content-Type": "application/json" });
          response.end(JSON.stringify({ ok: true, text }));
        } catch (error) {
          response.writeHead(500, { "Content-Type": "application/json" });
          response.end(
            JSON.stringify({
              ok: false,
              error: error instanceof Error ? error.message : String(error),
            }),
          );
        }
      })();
    });
    return;
  }
  response.writeHead(404, { "Content-Type": "text/plain" });
  response.end("not found\n");
});

function staticFile(filePath: string): Buffer {
  return readFileSync(filePath);
}

async function main(): Promise<void> {
  await playground.startRelay();
  await playground.startMoqt();
  server.listen(Number(new URL(`http://${HTTP_BIND}`).port), "127.0.0.1", () => {
    console.log(`Moqumoqu playground: http://${HTTP_BIND}/`);
    console.log(`relay: ${relayAddress} (identity: ${identityDir})`);
  });
}

process.on("SIGINT", () => {
  playground.stop();
  process.exit(0);
});
process.on("SIGTERM", () => {
  playground.stop();
  process.exit(0);
});

main().catch((error) => {
  console.error(error);
  playground.stop();
  process.exit(1);
});
