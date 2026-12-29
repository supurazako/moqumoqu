import { renderLessonNav } from "./shared.js";

type SubscriberId = "A" | "B";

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

interface StatusEvent {
  type: "status";
  relay: string;
  connected: boolean;
  joined: boolean;
  framesPublished: number;
  received: Record<SubscriberId, number>;
  frames: FrameRecord[];
  history: FrameDelivery[];
}

interface PublishedEvent {
  type: "published";
  groupId: number;
  groupLabel: number;
  image: string;
  framesPublished: number;
  received: Record<SubscriberId, number>;
  frames: FrameRecord[];
}

interface JoinedEvent {
  type: "joined";
  joined: boolean;
  received: Record<SubscriberId, number>;
}

interface ReceivedEvent {
  type: "received";
  groupId: number;
  groupLabel: number;
  objectId: number;
  image: string;
  subscriber: SubscriberId;
  deliveredTo: SubscriberId[];
  received: Record<SubscriberId, number>;
}

interface FetchedEvent {
  type: "fetched";
  groupId: number;
  groupLabel: number;
  image: string;
  objectCount: number;
  objects: FrameDelivery[];
  received: Record<SubscriberId, number>;
}

type ServerEvent =
  | StatusEvent
  | PublishedEvent
  | JoinedEvent
  | ReceivedEvent
  | FetchedEvent;

const SUBSCRIBERS: SubscriberId[] = ["A", "B"];

const publishButton = document.getElementById("publish-button") as HTMLButtonElement;
const publishErrorEl = document.getElementById("publish-error")!;
const previewEl = document.getElementById("publisher-preview")!;
const framesPublishedEl = document.getElementById("frames-published")!;
const relayStateEl = document.getElementById("relay-state")!;
const relayDot = document.getElementById("relay-dot")!;
const relayAddressEl = document.getElementById("relay-address")!;
const relayFramesEl = document.getElementById("relay-frames")!;
const joinButton = document.getElementById("join-button") as HTMLButtonElement;
const joinStatusEl = document.getElementById("join-status")!;
const fetchButton = document.getElementById("fetch-button") as HTMLButtonElement;
const fetchStatusEl = document.getElementById("fetch-status")!;

const receivedEls: Record<SubscriberId, HTMLElement> = {
  A: document.getElementById("received-A")!,
  B: document.getElementById("received-B")!,
};
const messageLists: Record<SubscriberId, HTMLUListElement> = {
  A: document.getElementById("messages-A") as HTMLUListElement,
  B: document.getElementById("messages-B") as HTMLUListElement,
};

let deliveryHistory: FrameDelivery[] = [];
let frames: FrameRecord[] = [];
let joined = false;

renderLessonNav(window.location.pathname);

function setRelayState(connected: boolean, address?: string): void {
  relayStateEl.textContent = connected ? "connected" : "starting...";
  relayStateEl.classList.toggle("online", connected);
  relayDot.classList.toggle("online", connected);
  if (address) relayAddressEl.textContent = address;
}

function renderCounts(
  framesPublished: number,
  received: Record<SubscriberId, number>,
): void {
  framesPublishedEl.textContent = String(framesPublished);
  for (const id of SUBSCRIBERS) {
    receivedEls[id].textContent = String(received[id]);
  }
}

function renderPreview(image: string | undefined): void {
  if (!image) {
    const empty = document.createElement("p");
    empty.className = "preview-empty";
    empty.textContent = "No frames published yet.";
    previewEl.replaceChildren(empty);
    return;
  }
  const img = document.createElement("img");
  img.className = "frame-thumb";
  img.src = image;
  img.alt = "Latest published frame";
  previewEl.replaceChildren(img);
}

function renderFrames(): void {
  if (frames.length === 0) {
    relayFramesEl.textContent = "No frames published yet.";
    return;
  }
  relayFramesEl.textContent = `Published frames: ${frames
    .map((frame) => `G${frame.groupLabel}`)
    .join(", ")}`;
}

function renderControls(): void {
  joinButton.disabled = joined;
  joinButton.textContent = joined ? "Joined" : "Join late";
  joinStatusEl.textContent = joined
    ? "Subscriber B joined after earlier frames."
    : "Subscriber B is not subscribed yet.";
  const firstFrame = frames[0];
  fetchButton.disabled = !joined || !firstFrame;
  fetchButton.textContent = firstFrame
    ? `Fetch cached G${firstFrame.groupLabel}`
    : "Fetch cached frame";
}

function renderMessages(): void {
  for (const id of SUBSCRIBERS) {
    const list = messageLists[id];
    const entries = deliveryHistory.filter((entry) => entry.deliveredTo.includes(id));
    if (entries.length === 0) {
      const empty = document.createElement("li");
      empty.className = "empty";
      if (id === "B" && !joined) {
        empty.textContent = "Not subscribed yet.";
      } else if (id === "B") {
        empty.textContent = "Joined late. Waiting for new frames...";
      } else {
        empty.textContent = "Waiting for a frame...";
      }
      list.replaceChildren(empty);
      continue;
    }
    list.replaceChildren(
      ...entries.map((entry) => {
        const item = document.createElement("li");
        item.className = "frame-entry";
        const meta = document.createElement("span");
        meta.className = "frame-meta";
        meta.textContent = `G${entry.groupLabel} · O${entry.objectId}`;
        const img = document.createElement("img");
        img.className = "frame-thumb";
        img.src = entry.image;
        img.alt = `Frame ${entry.groupLabel}`;
        item.append(meta, img);
        return item;
      }),
    );
    list.scrollTop = list.scrollHeight;
  }
}

function upsertEntry(
  groupId: number,
  groupLabel: number,
  objectId: number,
  image: string,
): FrameDelivery {
  let entry = deliveryHistory.find(
    (item) => item.groupId === groupId && item.objectId === objectId,
  );
  if (!entry) {
    entry = { groupId, groupLabel, objectId, image, deliveredTo: [] };
    deliveryHistory.push(entry);
    deliveryHistory.sort(
      (a, b) => a.groupId - b.groupId || a.objectId - b.objectId,
    );
    if (deliveryHistory.length > 50) deliveryHistory.shift();
  }
  return entry;
}

function addDelivered(entry: FrameDelivery, subscribers: SubscriberId[]): void {
  for (const id of subscribers) {
    if (!entry.deliveredTo.includes(id)) entry.deliveredTo.push(id);
  }
}

function handleEvent(message: ServerEvent): void {
  if (message.type === "status") {
    joined = message.joined;
    frames = message.frames;
    deliveryHistory = message.history;
    setRelayState(message.connected, message.relay);
    renderCounts(message.framesPublished, message.received);
    renderPreview(frames.at(-1)?.image);
    renderFrames();
    renderControls();
    renderMessages();
    return;
  }
  if (message.type === "published") {
    frames = message.frames;
    renderCounts(message.framesPublished, message.received);
    renderPreview(message.image);
    renderFrames();
    renderControls();
    return;
  }
  if (message.type === "joined") {
    joined = message.joined;
    for (const id of SUBSCRIBERS) {
      receivedEls[id].textContent = String(message.received[id]);
    }
    renderControls();
    renderMessages();
    return;
  }
  if (message.type === "received") {
    const entry = upsertEntry(
      message.groupId,
      message.groupLabel,
      message.objectId,
      message.image,
    );
    addDelivered(entry, [...message.deliveredTo, message.subscriber]);
    renderMessages();
    for (const id of SUBSCRIBERS) {
      receivedEls[id].textContent = String(message.received[id]);
    }
    return;
  }
  if (message.type === "fetched") {
    for (const object of message.objects) {
      const entry = upsertEntry(
        object.groupId,
        object.groupLabel,
        object.objectId,
        object.image,
      );
      addDelivered(entry, object.deliveredTo);
    }
    for (const id of SUBSCRIBERS) {
      receivedEls[id].textContent = String(message.received[id]);
    }
    fetchStatusEl.classList.remove("error");
    fetchStatusEl.textContent = `Fetched G${message.groupLabel} (${message.objectCount} object${
      message.objectCount === 1 ? "" : "s"
    }) from the relay cache.`;
    renderMessages();
  }
}

publishButton.addEventListener("click", () => {
  publishButton.disabled = true;
  publishErrorEl.textContent = "";
  void (async () => {
    try {
      const response = await fetch("/api/lessons/3/publish", { method: "POST" });
      const result = (await response.json()) as { ok: boolean; error?: string };
      if (!response.ok || !result.ok) {
        throw new Error(result.error ?? `publish failed (${response.status})`);
      }
    } catch (error) {
      publishErrorEl.textContent = error instanceof Error ? error.message : String(error);
    } finally {
      publishButton.disabled = false;
    }
  })();
});

joinButton.addEventListener("click", () => {
  joinButton.disabled = true;
  joinStatusEl.classList.remove("error");
  joinStatusEl.textContent = "Joining...";
  void (async () => {
    try {
      const response = await fetch("/api/lessons/3/join", { method: "POST" });
      const result = (await response.json()) as { ok: boolean; error?: string };
      if (!response.ok || !result.ok) {
        throw new Error(result.error ?? `join failed (${response.status})`);
      }
      joined = true;
    } catch (error) {
      joinStatusEl.classList.add("error");
      joinStatusEl.textContent = error instanceof Error ? error.message : String(error);
      joinButton.disabled = false;
      return;
    }
    renderControls();
    renderMessages();
  })();
});

fetchButton.addEventListener("click", () => {
  fetchButton.disabled = true;
  fetchStatusEl.classList.remove("error");
  fetchStatusEl.textContent = "Fetching from relay cache...";
  void (async () => {
    try {
      const response = await fetch("/api/lessons/3/fetch", { method: "POST" });
      const result = (await response.json()) as { ok: boolean; error?: string };
      if (!response.ok || !result.ok) {
        throw new Error(result.error ?? `fetch failed (${response.status})`);
      }
    } catch (error) {
      fetchStatusEl.classList.add("error");
      fetchStatusEl.textContent = error instanceof Error ? error.message : String(error);
    } finally {
      renderControls();
    }
  })();
});

const events = new EventSource("/api/lessons/3/events");
events.onmessage = (event) => {
  handleEvent(JSON.parse(event.data) as ServerEvent);
};
events.onerror = () => {
  setRelayState(false);
  relayStateEl.textContent = "reconnecting...";
};

setRelayState(false);
renderCounts(0, { A: 0, B: 0 });
renderPreview(undefined);
renderFrames();
renderControls();
renderMessages();
