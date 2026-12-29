import type { IncomingMessage, ServerResponse } from "node:http";

import type {
  Publisher,
  Relay,
  Subscription,
} from "../../../../bindings/node/dist/index.js";
import { readJsonBody, sendError, sendJson } from "../http.js";
import type { Lesson } from "../lesson.js";
import { connectLocalWithRetry } from "../playground.js";

const SUBSCRIBERS = ["A", "B"] as const;
const MAX_MESSAGE_BYTES = 200;
const HISTORY_LIMIT = 20;

type SubscriberId = (typeof SUBSCRIBERS)[number];

interface DeliveryEntry {
  id: number;
  text: string;
  deliveredTo: SubscriberId[];
}

export class Lesson1 implements Lesson {
  readonly path = "/lesson/1";
  readonly apiPrefix = "/api/lessons/1";
  readonly page = "lesson-1.html";

  #relay: Relay | null = null;
  #publisher: Publisher | null = null;
  #subscriptions: Partial<Record<SubscriberId, Subscription>> = {};
  #clients = new Set<ServerResponse>();
  #started: Promise<void> | null = null;
  #published = 0;
  #received: Record<SubscriberId, number> = { A: 0, B: 0 };
  #history: DeliveryEntry[] = [];

  constructor(private readonly relayAddress: string) {}

  ensureStarted(): Promise<void> {
    if (!this.#started) {
      this.#started = this.#start();
    }
    return this.#started;
  }

  async #start(): Promise<void> {
    const relay = await connectLocalWithRetry();
    this.#relay = relay;
    const track = relay.track("demo", "chat");
    this.#publisher = await track.publish();
    this.#subscriptions.A = await track.subscribe();
    this.#subscriptions.B = await track.subscribe();
    for (const id of SUBSCRIBERS) {
      void this.#receiveLoop(id);
    }
  }

  async #publish(text: string): Promise<void> {
    if (!this.#publisher) {
      throw new Error("relay not connected");
    }
    this.#published += 1;
    const entry: DeliveryEntry = {
      id: this.#published,
      text,
      deliveredTo: [],
    };
    this.#history.push(entry);
    if (this.#history.length > HISTORY_LIMIT) {
      this.#history.shift();
    }
    try {
      const groupId = await this.#publisher.send(text);
      this.#broadcast({
        type: "published",
        id: entry.id,
        text,
        groupId,
        published: this.#published,
        received: { ...this.#received },
        deliveredTo: [...entry.deliveredTo],
      });
    } catch (error) {
      this.#history = this.#history.filter((item) => item !== entry);
      this.#published -= 1;
      throw error;
    }
  }

  async #receiveLoop(id: SubscriberId): Promise<void> {
    const subscription = this.#subscriptions[id];
    while (this.#subscriptions[id] === subscription && subscription) {
      try {
        const payload = await subscription.next(1000);
        if (!payload) continue;
        const text = Buffer.from(payload).toString("utf8");
        this.#received[id] += 1;
        const entry = this.#history.find(
          (item) => item.text === text && !item.deliveredTo.includes(id),
        );
        if (entry) {
          entry.deliveredTo.push(id);
        }
        this.#broadcast({
          type: "received",
          id: entry?.id ?? null,
          subscriber: id,
          text,
          deliveredTo: entry ? [...entry.deliveredTo] : [],
          received: { ...this.#received },
        });
      } catch (error) {
        console.error(`receive ${id} failed:`, error);
        await new Promise((resolve) => setTimeout(resolve, 500));
      }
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
      relay: this.relayAddress,
      connected: this.#publisher !== null,
      published: this.#published,
      received: { ...this.#received },
      history: this.#history.map((entry) => ({
        ...entry,
        deliveredTo: [...entry.deliveredTo],
      })),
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

    if (request.method === "POST" && pathname === `${this.apiPrefix}/publish`) {
      let value: { text?: unknown };
      try {
        value = (await readJsonBody(request)) as { text?: unknown };
      } catch (error) {
        sendError(response, 400, error instanceof Error ? error.message : String(error));
        return true;
      }
      if (typeof value.text !== "string") {
        sendError(response, 400, "text must be a string");
        return true;
      }
      const text = value.text.trim();
      if (!text || Buffer.byteLength(text) > MAX_MESSAGE_BYTES) {
        sendError(response, 400, `text must be 1-${MAX_MESSAGE_BYTES} bytes`);
        return true;
      }
      try {
        await this.#publish(text);
        sendJson(response, 200, { ok: true, text });
      } catch (error) {
        sendError(response, 500, error instanceof Error ? error.message : String(error));
      }
      return true;
    }

    return false;
  }

  stop(): void {
    this.#subscriptions = {};
    this.#clients.clear();
  }
}
