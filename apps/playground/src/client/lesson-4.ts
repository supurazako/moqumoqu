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
  framesPublished: number;
  paused: Record<SubscriberId, boolean>;
  missed: Record<SubscriberId, number>;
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
  paused: Record<SubscriberId, boolean>;
  missed: Record<SubscriberId, number>;
  received: Record<SubscriberId, number>;
  frames: FrameRecord[];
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

interface ControlEvent {
  type: "control";
  subscriber: SubscriberId;
  paused: Record<SubscriberId, boolean>;
  missed: Record<SubscriberId, number>;
  received: Record<SubscriberId, number>;
}

type ServerEvent = StatusEvent | PublishedEvent | ReceivedEvent | ControlEvent;

const SUBSCRIBERS: SubscriberId[] = ["A", "B"];

const publishButton = document.getElementById("publish-button") as HTMLButtonElement;
const publishErrorEl = document.getElementById("publish-error")!;
const previewEl = document.getElementById("publisher-preview")!;
const framesPublishedEl = document.getElementById("frames-published")!;
const relayStateEl = document.getElementById("relay-state")!;
const relayDot = document.getElementById("relay-dot")!;
const relayAddressEl = document.getElementById("relay-address")!;
const relayFramesEl = document.getElementById("relay-frames")!;

const receivedEls: Record<SubscriberId, HTMLElement> = {
  A: document.getElementById("received-A")!,
  B: document.getElementById("received-B")!,
};
const messageLists: Record<SubscriberId, HTMLUListElement> = {
  A: document.getElementById("messages-A") as HTMLUListElement,
  B: document.getElementById("messages-B") as HTMLUListElement,
};
const toggleButtons: Record<SubscriberId, HTMLButtonElement> = {
  A: document.getElementById("toggle-A") as HTMLButtonElement,
  B: document.getElementById("toggle-B") as HTMLButtonElement,
};
const stateEls: Record<SubscriberId, HTMLElement> = {
  A: document.getElementById("state-A")!,
  B: document.getElementById("state-B")!,
};

let deliveryHistory: FrameDelivery[] = [];
let frames: FrameRecord[] = [];
let framesPublished = 0;
let paused: Record<SubscriberId, boolean> = { A: false, B: false };
let missed: Record<SubscriberId, number> = { A: 0, B: 0 };

renderLessonNav(window.location.pathname);

function setRelayState(connected: boolean, address?: string): void {
  relayStateEl.textContent = connected ? "connected" : "starting...";
  relayStateEl.classList.toggle("online", connected);
  relayDot.classList.toggle("online", connected);
  if (address) relayAddressEl.textContent = address;
}

function renderCounts(received: Record<SubscriberId, number>): void {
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

function renderSubscriberStates(): void {
  for (const id of SUBSCRIBERS) {
    const button = toggleButtons[id];
    const stateEl = stateEls[id];
    button.textContent = paused[id] ? "Resume" : "Pause";
    stateEl.classList.remove("error");
    stateEl.classList.toggle("paused", paused[id]);
    if (paused[id]) {
      stateEl.textContent = `Paused · missed ${missed[id]} frame${
        missed[id] === 1 ? "" : "s"
      }`;
    } else if (missed[id] > 0) {
      stateEl.textContent = `Live · missed ${missed[id]} frame${
        missed[id] === 1 ? "" : "s"
      } while paused`;
    } else {
      stateEl.textContent = "Live";
    }
  }
}

function renderMessages(): void {
  for (const id of SUBSCRIBERS) {
    const list = messageLists[id];
    const entries = deliveryHistory.filter((entry) => entry.deliveredTo.includes(id));
    if (entries.length === 0) {
      const empty = document.createElement("li");
      empty.className = "empty";
      empty.textContent = paused[id]
        ? "Paused. No frames will arrive until resumed."
        : "Waiting for a frame...";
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
    frames = message.frames;
    framesPublished = message.framesPublished;
    paused = message.paused;
    missed = message.missed;
    deliveryHistory = message.history;
    setRelayState(message.connected, message.relay);
    renderCounts(message.received);
    renderPreview(frames.at(-1)?.image);
    renderFrames();
    renderSubscriberStates();
    renderMessages();
    return;
  }
  if (message.type === "published") {
    frames = message.frames;
    framesPublished = message.framesPublished;
    paused = message.paused;
    missed = message.missed;
    renderCounts(message.received);
    renderPreview(message.image);
    renderFrames();
    renderSubscriberStates();
    return;
  }
  if (message.type === "control") {
    paused = message.paused;
    missed = message.missed;
    renderCounts(message.received);
    renderSubscriberStates();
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
  }
}

publishButton.addEventListener("click", () => {
  publishButton.disabled = true;
  publishErrorEl.textContent = "";
  void (async () => {
    try {
      const response = await fetch("/api/lessons/4/publish", { method: "POST" });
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

for (const id of SUBSCRIBERS) {
  const button = toggleButtons[id];
  button.addEventListener("click", () => {
    button.disabled = true;
    const targetPaused = !paused[id];
    const stateEl = stateEls[id];
    stateEl.classList.remove("error");
    stateEl.textContent = targetPaused ? "Pausing..." : "Resuming...";
    void (async () => {
      try {
        const response = await fetch("/api/lessons/4/control", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ subscriber: id, paused: targetPaused }),
        });
        const result = (await response.json()) as {
          ok: boolean;
          error?: string;
          paused?: Record<SubscriberId, boolean>;
          missed?: Record<SubscriberId, number>;
          received?: Record<SubscriberId, number>;
        };
        if (!response.ok || !result.ok) {
          throw new Error(result.error ?? `control failed (${response.status})`);
        }
        if (result.paused && result.missed && result.received) {
          paused = result.paused;
          missed = result.missed;
          renderCounts(result.received);
        }
        renderSubscriberStates();
        renderMessages();
      } catch (error) {
        stateEl.classList.add("error");
        stateEl.textContent = error instanceof Error ? error.message : String(error);
      } finally {
        button.disabled = false;
      }
    })();
  });
}

const events = new EventSource("/api/lessons/4/events");
events.onmessage = (event) => {
  handleEvent(JSON.parse(event.data) as ServerEvent);
};
events.onerror = () => {
  setRelayState(false);
  relayStateEl.textContent = "reconnecting...";
};

setRelayState(false);
renderCounts({ A: 0, B: 0 });
renderPreview(undefined);
renderFrames();
renderSubscriberStates();
renderMessages();
