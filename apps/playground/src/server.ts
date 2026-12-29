import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { mkdir } from "node:fs/promises";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  connect,
  type Publisher,
  type Subscription,
} from "../../../bindings/node/dist/index.js";

const FRAME_WIDTH = 64;
const FRAME_HEIGHT = 36;
const FRAME_INTERVAL_MS = 100;
const HTTP_BIND = process.env.PLAYGROUND_HTTP_BIND ?? "127.0.0.1:8090";
const RELAY_BIND = "127.0.0.1:14600";

const here = path.dirname(fileURLToPath(import.meta.url));
const playgroundRoot = path.resolve(here, "..");
const repoRoot = path.resolve(playgroundRoot, "..", "..");
const publicRoot = path.resolve(playgroundRoot, "public");
const identityDir = path.resolve(playgroundRoot, ".runtime", "relay-identity");
const relayBin = process.env.RELAY_BIN ?? path.resolve(repoRoot, "target", "debug", "relay");
const relayPort = process.env.PLAYGROUND_RELAY_PORT ?? "14600";
const relayAddress = `127.0.0.1:${relayPort}`;
const certPath = path.resolve(identityDir, "relay-cert.der");

interface FrameHeader {
  seq: number;
  width: number;
  height: number;
}

function encodeFrame(seq: number, width: number, height: number): Buffer {
  const pixels = Buffer.alloc(width * height * 4);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const offset = (y * width + x) * 4;
      const bar = Math.floor((x * 7) / width);
      const movingX = (seq * 3) % width;
      const movingY = (seq * 2) % height;
      const white = Math.abs(x - movingX) < 4 || Math.abs(y - movingY) < 2;
      if (white) {
        pixels[offset] = 255;
        pixels[offset + 1] = 255;
        pixels[offset + 2] = 255;
      } else {
        const palette = [
          [235, 235, 235],
          [235, 235, 40],
          [40, 235, 235],
          [40, 235, 40],
          [235, 40, 235],
          [235, 40, 40],
          [40, 40, 235],
        ][Math.min(bar, 6)];
        const shade = y < (height * 3) / 4 ? 1 : 0.55;
        pixels[offset] = Math.floor(palette[0] * shade);
        pixels[offset + 1] = Math.floor(palette[1] * shade);
        pixels[offset + 2] = Math.floor(palette[2] * shade);
      }
      pixels[offset + 3] = 255;
    }
  }
  const header = Buffer.alloc(12);
  header.write("MOQF", 0, "ascii");
  header.writeUInt32LE(seq, 4);
  header.writeUInt16LE(width, 8);
  header.writeUInt16LE(height, 10);
  return Buffer.concat([header, pixels]);
}

function decodeFrame(payload: Uint8Array): { header: FrameHeader; pixels: Buffer } | null {
  const data = Buffer.from(payload);
  if (data.length < 12 || data.subarray(0, 4).toString("ascii") !== "MOQF") {
    return null;
  }
  return {
    header: {
      seq: data.readUInt32LE(4),
      width: data.readUInt16LE(8),
      height: data.readUInt16LE(10),
    },
    pixels: data.subarray(12),
  };
}

class Playground {
  relay: ChildProcess | null = null;
  publisher: Publisher | null = null;
  subscription: Subscription | null = null;
  clients = new Set<http.ServerResponse>();
  running = true;
  published = 0;
  received = 0;
  timer: NodeJS.Timeout | null = null;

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
    for (let attempt = 0; attempt < 50; attempt++) {
      if (existsSync(certPath)) return;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    throw new Error("relay did not create its certificate in time");
  }

  async startMoqt(): Promise<void> {
    const publisherRelay = await connect({ relay: relayAddress, certPath });
    const subscriberRelay = await connect({ relay: relayAddress, certPath });
    this.publisher = await publisherRelay.publish("demo", "live");
    this.subscription = await subscriberRelay.subscribe("demo", "live");
    void this.receiveLoop();
    this.timer = setInterval(() => void this.publishFrame(), FRAME_INTERVAL_MS);
  }

  async publishFrame(): Promise<void> {
    if (!this.running || !this.publisher) return;
    try {
      const seq = this.published;
      const frame = encodeFrame(seq, FRAME_WIDTH, FRAME_HEIGHT);
      await this.publisher.send(frame);
      this.published += 1;
    } catch (error) {
      console.error("publish failed:", error);
    }
  }

  async receiveLoop(): Promise<void> {
    while (this.subscription) {
      try {
        const payload = await this.subscription.next(1000);
        if (!payload) continue;
        const frame = decodeFrame(payload);
        if (!frame) continue;
        this.received += 1;
        this.broadcast({
          type: "frame",
          seq: frame.header.seq,
          width: frame.header.width,
          height: frame.header.height,
          pixels: frame.pixels.toString("base64"),
          published: this.published,
          received: this.received,
          running: this.running,
        });
      } catch (error) {
        console.error("receive failed:", error);
        await new Promise((resolve) => setTimeout(resolve, 500));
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
      running: this.running,
      published: this.published,
      received: this.received,
      width: FRAME_WIDTH,
      height: FRAME_HEIGHT,
    };
  }

  setRunning(running: boolean): void {
    this.running = running;
    this.broadcast(this.status());
  }

  stop(): void {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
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
  if (request.method === "POST" && url.pathname === "/api/stream") {
    let body = "";
    request.on("data", (chunk) => {
      body += chunk;
      if (body.length > 4096) request.destroy();
    });
    request.on("end", () => {
      try {
        const value = JSON.parse(body || "{}") as { running?: boolean };
        playground.setRunning(value.running !== false);
        response.writeHead(200, { "Content-Type": "application/json" });
        response.end(JSON.stringify({ ok: true, running: playground.running }));
      } catch {
        response.writeHead(400, { "Content-Type": "application/json" });
        response.end(JSON.stringify({ ok: false, error: "invalid JSON" }));
      }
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
