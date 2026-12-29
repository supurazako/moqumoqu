import type { IncomingMessage, ServerResponse } from "node:http";

import type {
  Publisher,
  Relay,
  Subscription,
  Track,
} from "../../../../bindings/node/dist/index.js";
import { frameImage, makeFrameSvg } from "../frames.js";
import { readJsonBody, sendError, sendJson } from "../http.js";
import type { Lesson } from "../lesson.js";
import { connectLocalWithRetry } from "../playground.js";

const SUBSCRIBERS = ["A", "B"] as const;
const HISTORY_LIMIT = 50;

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

export class Lesson4 implements Lesson {
  readonly path = "/lesson/4";
  readonly apiPrefix = "/api/lessons/4";
  readonly page = "lesson-4.html";

  #relay: Relay | null = null;
  #track: Track | null = null;
  #publisher: Publisher | null = null;
  #subscriptions: Record<SubscriberId, Subscription | null> = { A: null, B: null };
  #clients = new Set<ServerResponse>();
  #started: Promise<void> | null = null;
  #nextFrame = 0;
  #framesPublished = 0;
  #received: Record<SubscriberId, number> = { A: 0, B: 0 };
  #missed: Record<SubscriberId, number> = { A: 0, B: 0 };
  #paused: Record<SubscriberId, boolean> = { A: false, B: false };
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
    const track = relay.track("demo", "control");
    this.#track = track;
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
    const pausedDuringPublish = { ...this.#paused };
    const groupId = await this.#publisher.send(payload);
    this.#nextFrame = seq;
    const groupLabel = this.#groupLabel(groupId);
    const frame: FrameRecord = {
      groupId,
      groupLabel,
      image: frameImage(payload),
    };
    this.#frames.push(frame);
    this.#framesPublished += 1;
    for (const id of SUBSCRIBERS) {
      if (pausedDuringPublish[id]) {
        this.#missed[id] += 1;
      }
    }
    this.#broadcast({
      type: "published",
      ...this.#copyFrame(frame),
      framesPublished: this.#framesPublished,
      paused: { ...this.#paused },
      missed: { ...this.#missed },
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

  async #setPaused(id: SubscriberId, paused: boolean): Promise<void> {
    if (this.#paused[id] === paused) {
      return;
    }
    const subscription = this.#subscriptions[id];
    if (!subscription) {
      throw new Error(`Subscriber ${id} is not connected`);
    }
    if (paused) {
      await subscription.pause();
    } else {
      await subscription.resume();
    }
    this.#paused[id] = paused;
    this.#broadcast({
      type: "control",
      subscriber: id,
      paused: { ...this.#paused },
      missed: { ...this.#missed },
      received: { ...this.#received },
    });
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
      framesPublished: this.#framesPublished,
      paused: { ...this.#paused },
      missed: { ...this.#missed },
      received: { ...this.#received },
      frames: this.#frames.map((frame) => this.#copyFrame(frame)),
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

    if (request.method === "POST" && pathname === `${this.apiPrefix}/control`) {
      let value: { subscriber?: unknown; paused?: unknown };
      try {
        value = (await readJsonBody(request)) as {
          subscriber?: unknown;
          paused?: unknown;
        };
      } catch (error) {
        sendError(response, 400, error instanceof Error ? error.message : String(error));
        return true;
      }
      if (value.subscriber !== "A" && value.subscriber !== "B") {
        sendError(response, 400, "subscriber must be A or B");
        return true;
      }
      if (typeof value.paused !== "boolean") {
        sendError(response, 400, "paused must be a boolean");
        return true;
      }
      try {
        await this.#setPaused(value.subscriber, value.paused);
        sendJson(response, 200, {
          ok: true,
          paused: { ...this.#paused },
          missed: { ...this.#missed },
          received: { ...this.#received },
        });
      } catch (error) {
        sendError(response, 500, error instanceof Error ? error.message : String(error));
      }
      return true;
    }

    return false;
  }

  stop(): void {
    this.#subscriptions = { A: null, B: null };
    this.#clients.clear();
  }
}
