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
const MAX_GROUP_OBJECTS = 8;
const MAX_OBJECT_BYTES = 200;
const HISTORY_LIMIT = 50;

type SubscriberId = (typeof SUBSCRIBERS)[number];

interface ObjectDelivery {
  groupId: number;
  groupLabel: number;
  objectId: number;
  text: string;
  deliveredTo: SubscriberId[];
}

export class Lesson2 implements Lesson {
  readonly path = "/lesson/2";
  readonly apiPrefix = "/api/lessons/2";
  readonly page = "lesson-2.html";

  #relay: Relay | null = null;
  #publisher: Publisher | null = null;
  #subscriptions: Partial<Record<SubscriberId, Subscription>> = {};
  #clients = new Set<ServerResponse>();
  #started: Promise<void> | null = null;
  #groupsPublished = 0;
  #objectsPublished = 0;
  #received: Record<SubscriberId, number> = { A: 0, B: 0 };
  #history: ObjectDelivery[] = [];
  #groupLabels = new Map<number, number>();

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
    const track = relay.track("demo", "groups");
    this.#publisher = await track.publish();
    this.#subscriptions.A = await track.subscribe();
    this.#subscriptions.B = await track.subscribe();
    for (const id of SUBSCRIBERS) {
      void this.#receiveLoop(id);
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

  async #publishGroup(objects: string[]): Promise<number> {
    if (!this.#publisher) {
      throw new Error("relay not connected");
    }
    const groupId = await this.#publisher.sendGroup(objects);
    const groupLabel = this.#groupLabel(groupId);
    this.#groupsPublished += 1;
    this.#objectsPublished += objects.length;
    this.#broadcast({
      type: "published",
      groupId,
      groupLabel,
      objectCount: objects.length,
      groupsPublished: this.#groupsPublished,
      objectsPublished: this.#objectsPublished,
      received: { ...this.#received },
    });
    return groupId;
  }

  async #receiveLoop(id: SubscriberId): Promise<void> {
    const subscription = this.#subscriptions[id];
    while (this.#subscriptions[id] === subscription && subscription) {
      try {
        const payload = await subscription.nextObject(1000);
        if (!payload) continue;
        const text = Buffer.from(payload.data).toString("utf8");
        this.#received[id] += 1;
        let entry = this.#history.find(
          (item) => item.groupId === payload.groupId && item.objectId === payload.objectId,
        );
        if (!entry) {
          entry = {
            groupId: payload.groupId,
            groupLabel: this.#groupLabel(payload.groupId),
            objectId: payload.objectId,
            text,
            deliveredTo: [],
          };
          this.#history.push(entry);
          this.#history.sort(
            (a, b) => a.groupId - b.groupId || a.objectId - b.objectId,
          );
          if (this.#history.length > HISTORY_LIMIT) {
            this.#history.shift();
          }
        }
        if (!entry.deliveredTo.includes(id)) {
          entry.deliveredTo.push(id);
        }
        this.#broadcast({
          type: "received",
          groupId: payload.groupId,
          groupLabel: entry.groupLabel,
          objectId: payload.objectId,
          text,
          subscriber: id,
          deliveredTo: [...entry.deliveredTo],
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
      groupsPublished: this.#groupsPublished,
      objectsPublished: this.#objectsPublished,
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
      let value: { objects?: unknown };
      try {
        value = (await readJsonBody(request)) as { objects?: unknown };
      } catch (error) {
        sendError(response, 400, error instanceof Error ? error.message : String(error));
        return true;
      }
      if (!Array.isArray(value.objects) || value.objects.length === 0) {
        sendError(response, 400, "objects must be a non-empty array of strings");
        return true;
      }
      if (value.objects.length > MAX_GROUP_OBJECTS) {
        sendError(response, 400, `a group can have at most ${MAX_GROUP_OBJECTS} objects`);
        return true;
      }
      const objects: string[] = [];
      for (const item of value.objects) {
        if (typeof item !== "string") {
          sendError(response, 400, "each object must be a string");
          return true;
        }
        const text = item.trim();
        if (!text || Buffer.byteLength(text) > MAX_OBJECT_BYTES) {
          sendError(response, 400, `each object must be 1-${MAX_OBJECT_BYTES} bytes`);
          return true;
        }
        objects.push(text);
      }
      try {
        const groupId = await this.#publishGroup(objects);
        sendJson(response, 200, { ok: true, groupId, objectCount: objects.length });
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
