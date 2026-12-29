import { spawn, type ChildProcess } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { connectLocal, type Relay } from "../../../bindings/node/dist/index.js";

const here = path.dirname(fileURLToPath(import.meta.url));
export const playgroundRoot = path.resolve(here, "..");
export const publicRoot = path.resolve(playgroundRoot, "public");

const repoRoot = path.resolve(playgroundRoot, "..", "..");
const identityDir = path.resolve(playgroundRoot, ".runtime", "relay-identity");
export const relayBin = process.env.RELAY_BIN ?? path.resolve(repoRoot, "target", "debug", "relay");
const relayPort = process.env.PLAYGROUND_RELAY_PORT ?? "14600";

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export class LocalRelay {
  readonly address = `127.0.0.1:${relayPort}`;
  readonly certPath = path.resolve(identityDir, "relay-cert.der");
  relay: ChildProcess | null = null;

  async start(): Promise<void> {
    if (!existsSync(relayBin)) {
      throw new Error(`relay binary not found: ${relayBin}. Run cargo build -p relay.`);
    }
    await mkdir(identityDir, { recursive: true });
    this.relay = spawn(
      relayBin,
      ["--bind", this.address, "--identity-dir", identityDir],
      {
        stdio: ["ignore", "ignore", "inherit"],
        env: { ...process.env, RUST_LOG: process.env.RUST_LOG ?? "warn" },
      },
    );
    process.env.MOQUMOQU_RELAY = this.address;
    process.env.MOQUMOQU_CERT_PATH = this.certPath;
  }

  stop(): void {
    this.relay?.kill();
    this.relay = null;
  }
}

export async function connectWithRetry(connect: () => Promise<Relay>): Promise<Relay> {
  let lastError: unknown = null;
  for (let attempt = 0; attempt < 50; attempt++) {
    try {
      return await connect();
    } catch (error) {
      lastError = error;
      await delay(100);
    }
  }
  throw lastError instanceof Error ? lastError : new Error(String(lastError));
}

export function connectLocalWithRetry(): Promise<Relay> {
  return connectWithRetry(connectLocal);
}
