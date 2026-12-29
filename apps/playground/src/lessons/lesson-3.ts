import type { IncomingMessage, ServerResponse } from "node:http";

import type {
  Publisher,
  Relay,
  Subscription,
  Track,
} from "../../../../bindings/node/dist/index.js";
import { readJsonBody, sendError, sendJson } from "../http.js";
import type { Lesson } from "../lesson.js";
import { connectLocalWithRetry } from "../playground.js";

const SUBSCRIBERS = ["A", "B"] as const;
const MAX_GROUP_OBJECTS = 8;
const MAX_OBJECT_BYTES = 200;
const HISTORY_LIMIT = 50;

type SubscriberId = (typeof SUBSCRIBERS)[number];

interface GroupRecord {
  groupId: number;
  groupLabel: number;
  objectCount: number;
}

interface ObjectDelivery {
  groupId: number;
  groupLabel: number;
  objectId: number;
  text: string;
  deliveredTo: SubscriberId[];
}

export class Lesson3 implements Lesson {
  readonly path = "/lesson/3";
  readonly apiPrefix = "/api/lessons/3";
  readonly page = "lesson-3.html";

  #relay: Relay | null = null;
  #track: Track | null = null;
  #publisher: Publisher | null = null;
  #subscriptions: Partial<Record<SubscriberId, Subscription>> = {};
  #clients = new Set<ServerResponse>();
  #started: Promise<void> | null = null;
  #groupsPublished = 0;
  #objectsPublished = 0;
  #received: Record<SubscriberId, number> = { A: 0, B: 0 };
  #history: ObjectDelivery[] = [];
  #groups: GroupRecord[] = [];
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
    const track = relay.track("demo", "cache");
    this.#track = track;
    this.#publisher = await track.publish();
    this.#subscriptions.A = await track.subscribe();
    void this.#receiveLoop("A");
  }

  #groupLabel(groupId: number): number {
    let label = this.#groupLabels.get(groupId);
    if (label === undefined) {
      label = this.#groupLabels.size + 1;
      this.#groupLabels.set(groupId, label);
    }
    return label;
  }

  #copyGroup(group: GroupRecord): GroupRecord {
    return { ...group };
  }

  #copyHistory(): ObjectDelivery[] {
    return this.#history.map((entry) => ({
      ...entry,
      deliveredTo: [...entry.deliveredTo],
    }));
  }

  #upsertDelivery(
    groupId: number,
    groupLabel: number,
    objectId: number,
    text: string,
  ): ObjectDelivery {
    let entry = this.#history.find(
      (item) => item.groupId === groupId && item.objectId === objectId,
    );
    if (!entry) {
      entry = { groupId, groupLabel, objectId, text, deliveredTo: [] };
      this.#history.push(entry);
      this.#history.sort((a, b) => a.groupId - b.groupId || a.objectId - b.objectId);
      if (this.#history.length > HISTORY_LIMIT) {
        this.#history.shift();
      }
    }
    return entry;
  }

  async #publishGroup(objects: string[]): Promise<GroupRecord> {
    if (!this.#publisher) {
      throw new Error("relay not connected");
    }
    const groupId = await this.#publisher.sendGroup(objects);
    const groupLabel = this.#groupLabel(groupId);
    const group: GroupRecord = {
      groupId,
      groupLabel,
      objectCount: objects.length,
    };
    this.#groups.push(group);
    this.#groupsPublished += 1;
    this.#objectsPublished += objects.length;
    this.#broadcast({
      type: "published",
      ...this.#copyGroup(group),
      groupsPublished: this.#groupsPublished,
      objectsPublished: this.#objectsPublished,
      received: { ...this.#received },
      groups: this.#groups.map((item) => this.#copyGroup(item)),
    });
    return group;
  }

  async #receiveLoop(id: SubscriberId): Promise<void> {
    const subscription = this.#subscriptions[id];
    while (this.#subscriptions[id] === subscription && subscription) {
      try {
        const payload = await subscription.nextObject(1000);
        if (!payload) continue;
        const text = Buffer.from(payload.data).toString("utf8");
        this.#received[id] += 1;
        const groupLabel = this.#groupLabel(payload.groupId);
        const entry = this.#upsertDelivery(
          payload.groupId,
          groupLabel,
          payload.objectId,
          text,
        );
        if (!entry.deliveredTo.includes(id)) {
          entry.deliveredTo.push(id);
        }
        this.#broadcast({
          type: "received",
          groupId: payload.groupId,
          groupLabel,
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

  async #joinLate(): Promise<void> {
    if (!this.#track || !this.#publisher) {
      throw new Error("relay not connected");
    }
    if (this.#subscriptions.B) {
      return;
    }
    const subscription = await this.#track.subscribe();
    this.#subscriptions.B = subscription;
    void this.#receiveLoop("B");
    this.#broadcast({
      type: "joined",
      joined: true,
      received: { ...this.#received },
    });
  }

  async #fetchFirstGroup(): Promise<{
    group: GroupRecord;
    objects: ObjectDelivery[];
  }> {
    const subscription = this.#subscriptions.B;
    if (!subscription) {
      throw new Error("Subscriber B has not joined yet");
    }
    const group = this.#groups[0];
    if (!group) {
      throw new Error("Publish a group before fetching it");
    }
    const fetched = await subscription.fetchGroup(group.groupId);
    const updated: ObjectDelivery[] = [];
    for (const object of fetched) {
      const text = Buffer.from(object.data).toString("utf8");
      const entry = this.#upsertDelivery(
        object.groupId,
        group.groupLabel,
        object.objectId,
        text,
      );
      if (!entry.deliveredTo.includes("B")) {
        entry.deliveredTo.push("B");
        this.#received.B += 1;
      }
      updated.push({ ...entry, deliveredTo: [...entry.deliveredTo] });
    }
    this.#broadcast({
      type: "fetched",
      groupId: group.groupId,
      groupLabel: group.groupLabel,
      objectCount: fetched.length,
      objects: updated,
      received: { ...this.#received },
    });
    return { group, objects: updated };
  }

  #broadcast(message: unknown): void {
    const data = `data: ${JSON.stringify(message)}\n\n`;
    for (const client of this.#clients) {
      client.write(data);
    }
  }

  #status(): unknown {
    const firstGroup = this.#groups[0];
    return {
      type: "status",
      relay: this.relayAddress,
      connected: this.#publisher !== null,
      joined: this.#subscriptions.B !== undefined,
      groupsPublished: this.#groupsPublished,
      objectsPublished: this.#objectsPublished,
      received: { ...this.#received },
      groups: this.#groups.map((group) => this.#copyGroup(group)),
      firstGroup: firstGroup ? this.#copyGroup(firstGroup) : null,
      history: this.#copyHistory(),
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
        const group = await this.#publishGroup(objects);
        sendJson(response, 200, {
          ok: true,
          groupId: group.groupId,
          groupLabel: group.groupLabel,
          objectCount: group.objectCount,
        });
      } catch (error) {
        sendError(response, 500, error instanceof Error ? error.message : String(error));
      }
      return true;
    }

    if (request.method === "POST" && pathname === `${this.apiPrefix}/join`) {
      try {
        await this.#joinLate();
        sendJson(response, 200, { ok: true, joined: true });
      } catch (error) {
        sendError(response, 500, error instanceof Error ? error.message : String(error));
      }
      return true;
    }

    if (request.method === "POST" && pathname === `${this.apiPrefix}/fetch`) {
      try {
        const result = await this.#fetchFirstGroup();
        sendJson(response, 200, {
          ok: true,
          groupId: result.group.groupId,
          groupLabel: result.group.groupLabel,
          objectCount: result.objects.length,
        });
      } catch (error) {
        sendError(response, 400, error instanceof Error ? error.message : String(error));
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
