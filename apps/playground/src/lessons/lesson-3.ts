import type { IncomingMessage, ServerResponse } from "node:http";

import type {
  Publisher,
  Relay,
  Subscription,
  Track,
} from "../../../../bindings/node/dist/index.js";
import { sendError, sendJson } from "../http.js";
import type { Lesson } from "../lesson.js";
import { connectLocalWithRetry } from "../playground.js";

const SUBSCRIBERS = ["A", "B"] as const;
const HISTORY_LIMIT = 50;
const FRAME_COLORS = [
  "#1a73e8",
  "#188038",
  "#9334e6",
  "#e37400",
  "#d93025",
  "#00897b",
];

type SubscriberId = (typeof SUBSCRIBERS)[number];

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
  deliveredTo: SubscriberId[];
}

function makeFrameSvg(seq: number): string {
  const background = FRAME_COLORS[(seq - 1) % FRAME_COLORS.length];
  const blockX = ((seq * 17) % 112) + 16;
  return [
    '<svg xmlns="http://www.w3.org/2000/svg" width="160" height="90" viewBox="0 0 160 90">',
    `<rect width="160" height="90" fill="${background}"/>`,
    '<rect x="0" y="66" width="160" height="24" fill="#000" opacity="0.16"/>',
    `<rect x="${blockX}" y="14" width="26" height="42" fill="#fff" opacity="0.28"/>`,
    `<circle cx="${blockX + 13}" cy="35" r="11" fill="none" stroke="#fff" stroke-width="3"/>`,
    '<text x="10" y="82" fill="#fff" font-family="Roboto,Arial,sans-serif" font-size="15" font-weight="700">Frame ',
    `${seq}</text>`,
    '<text x="10" y="18" fill="#fff" font-family="Roboto,Arial,sans-serif" font-size="8" opacity="0.85">MOQT frame</text>',
    "</svg>",
  ].join("");
}

function frameImage(payload: Uint8Array): string {
  return `data:image/svg+xml;base64,${Buffer.from(payload).toString("base64")}`;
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
  #nextFrame = 0;
  #received: Record<SubscriberId, number> = { A: 0, B: 0 };
  #history: FrameDelivery[] = [];
  #frames: FrameRecord[] = [];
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

  #copyFrame(frame: FrameRecord): FrameRecord {
    return { ...frame };
  }

  #copyHistory(): FrameDelivery[] {
    return this.#history.map((entry) => ({
      ...entry,
      deliveredTo: [...entry.deliveredTo],
    }));
  }

  #upsertDelivery(
    groupId: number,
    groupLabel: number,
    objectId: number,
    image: string,
  ): FrameDelivery {
    let entry = this.#history.find(
      (item) => item.groupId === groupId && item.objectId === objectId,
    );
    if (!entry) {
      entry = { groupId, groupLabel, objectId, image, deliveredTo: [] };
      this.#history.push(entry);
      this.#history.sort((a, b) => a.groupId - b.groupId || a.objectId - b.objectId);
      if (this.#history.length > HISTORY_LIMIT) {
        this.#history.shift();
      }
    }
    return entry;
  }

  async #publishNextFrame(): Promise<FrameRecord> {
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
    this.#frames.push(frame);
    this.#broadcast({
      type: "published",
      ...this.#copyFrame(frame),
      framesPublished: this.#frames.length,
      received: { ...this.#received },
      frames: this.#frames.map((item) => this.#copyFrame(item)),
    });
    return frame;
  }

  async #receiveLoop(id: SubscriberId): Promise<void> {
    const subscription = this.#subscriptions[id];
    while (this.#subscriptions[id] === subscription && subscription) {
      try {
        const payload = await subscription.nextObject(1000);
        if (!payload) continue;
        this.#received[id] += 1;
        const groupLabel = this.#groupLabel(payload.groupId);
        const image = frameImage(payload.data);
        const entry = this.#upsertDelivery(
          payload.groupId,
          groupLabel,
          payload.objectId,
          image,
        );
        if (!entry.deliveredTo.includes(id)) {
          entry.deliveredTo.push(id);
        }
        this.#broadcast({
          type: "received",
          groupId: payload.groupId,
          groupLabel,
          objectId: payload.objectId,
          image,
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
    frame: FrameRecord;
    objects: FrameDelivery[];
  }> {
    const subscription = this.#subscriptions.B;
    if (!subscription) {
      throw new Error("Subscriber B has not joined yet");
    }
    const frame = this.#frames[0];
    if (!frame) {
      throw new Error("Publish a frame before fetching it");
    }
    const fetched = await subscription.fetchGroup(frame.groupId);
    const updated: FrameDelivery[] = [];
    for (const object of fetched) {
      const image = frameImage(object.data);
      const entry = this.#upsertDelivery(
        object.groupId,
        frame.groupLabel,
        object.objectId,
        image,
      );
      if (!entry.deliveredTo.includes("B")) {
        entry.deliveredTo.push("B");
        this.#received.B += 1;
      }
      updated.push({ ...entry, deliveredTo: [...entry.deliveredTo] });
    }
    this.#broadcast({
      type: "fetched",
      groupId: frame.groupId,
      groupLabel: frame.groupLabel,
      image: frame.image,
      objectCount: fetched.length,
      objects: updated,
      received: { ...this.#received },
    });
    return { frame, objects: updated };
  }

  #broadcast(message: unknown): void {
    const data = `data: ${JSON.stringify(message)}\n\n`;
    for (const client of this.#clients) {
      client.write(data);
    }
  }

  #status(): unknown {
    const firstGroup = this.#frames[0];
    return {
      type: "status",
      relay: this.relayAddress,
      connected: this.#publisher !== null,
      joined: this.#subscriptions.B !== undefined,
      framesPublished: this.#frames.length,
      received: { ...this.#received },
      frames: this.#frames.map((frame) => this.#copyFrame(frame)),
      firstFrame: firstGroup ? this.#copyFrame(firstGroup) : null,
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
      try {
        const frame = await this.#publishNextFrame();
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
          groupId: result.frame.groupId,
          groupLabel: result.frame.groupLabel,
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
