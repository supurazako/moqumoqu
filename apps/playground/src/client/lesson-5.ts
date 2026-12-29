import { renderLessonNav } from "./shared.js";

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
}

interface StatusEvent {
  type: "status";
  relay: string;
  connected: boolean;
  subscribed: boolean;
  framesPublished: number;
  received: number;
  lastFrame: FrameRecord | null;
  history: FrameDelivery[];
}

interface PublishedEvent {
  type: "published";
  groupId: number;
  groupLabel: number;
  image: string;
  framesPublished: number;
  received: number;
}

interface ReceivedEvent {
  type: "received";
  groupId: number;
  groupLabel: number;
  objectId: number;
  image: string;
  received: number;
}

interface SubscribedEvent {
  type: "subscribed";
  subscribed: true;
}

type ServerEvent = StatusEvent | PublishedEvent | ReceivedEvent | SubscribedEvent;

interface AuthResponse {
  ok: boolean;
  error?: string;
  groupId?: number;
  groupLabel?: number;
}

const publishWrongButton = document.getElementById(
  "publish-wrong-token",
) as HTMLButtonElement;
const publishValidButton = document.getElementById(
  "publish-valid-token",
) as HTMLButtonElement;
const publishResultEl = document.getElementById("publish-result")!;
const previewEl = document.getElementById("publisher-preview")!;
const framesPublishedEl = document.getElementById("frames-published")!;

const subscribeAnonymousButton = document.getElementById(
  "subscribe-anonymous",
) as HTMLButtonElement;
const subscribeValidButton = document.getElementById(
  "subscribe-valid-token",
) as HTMLButtonElement;
const subscribeResultEl = document.getElementById("subscriber-result")!;
const receivedEl = document.getElementById("received")!;
const messagesEl = document.getElementById("messages") as HTMLUListElement;

const relayStateEl = document.getElementById("relay-state")!;
const relayDot = document.getElementById("relay-dot")!;
const relayAddressEl = document.getElementById("relay-address")!;

let deliveryHistory: FrameDelivery[] = [];
let subscribed = false;
let framesPublished = 0;
let received = 0;
let lastFrame: FrameRecord | null = null;
let pending = false;

renderLessonNav(window.location.pathname);

function setRelayState(connected: boolean, address?: string): void {
  relayStateEl.textContent = connected ? "connected" : "starting...";
  relayStateEl.classList.toggle("online", connected);
  relayDot.classList.toggle("online", connected);
  if (address) relayAddressEl.textContent = address;
}

function setResult(element: HTMLElement, ok: boolean, message: string): void {
  element.classList.toggle("error", !ok);
  element.classList.toggle("success", ok);
  element.textContent = message;
}

function renderAuthControls(): void {
  const publishDisabled = pending || !subscribed;
  publishWrongButton.disabled = publishDisabled;
  publishValidButton.disabled = publishDisabled;
  subscribeAnonymousButton.disabled = pending;
  subscribeValidButton.disabled = pending || subscribed;
  subscribeValidButton.textContent = subscribed
    ? "Subscribed with subscribe token"
    : "Subscribe with subscribe token";
}

function renderCounts(): void {
  framesPublishedEl.textContent = String(framesPublished);
  receivedEl.textContent = String(received);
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

function renderMessages(): void {
  if (deliveryHistory.length === 0) {
    const empty = document.createElement("li");
    empty.className = "empty";
    empty.textContent = subscribed
      ? "Authorized. Waiting for a frame..."
      : "Not subscribed yet.";
    messagesEl.replaceChildren(empty);
    return;
  }
  messagesEl.replaceChildren(
    ...deliveryHistory.map((entry) => {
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
  messagesEl.scrollTop = messagesEl.scrollHeight;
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
    entry = { groupId, groupLabel, objectId, image };
    deliveryHistory.push(entry);
    deliveryHistory.sort(
      (a, b) => a.groupId - b.groupId || a.objectId - b.objectId,
    );
    if (deliveryHistory.length > 20) deliveryHistory.shift();
  }
  return entry;
}

function handleEvent(message: ServerEvent): void {
  if (message.type === "status") {
    subscribed = message.subscribed;
    framesPublished = message.framesPublished;
    received = message.received;
    lastFrame = message.lastFrame;
    deliveryHistory = message.history;
    setRelayState(message.connected, message.relay);
    renderCounts();
    renderPreview(lastFrame?.image);
    renderAuthControls();
    renderMessages();
    return;
  }
  if (message.type === "subscribed") {
    subscribed = message.subscribed;
    renderAuthControls();
    renderMessages();
    return;
  }
  if (message.type === "published") {
    framesPublished = message.framesPublished;
    lastFrame = {
      groupId: message.groupId,
      groupLabel: message.groupLabel,
      image: message.image,
    };
    renderCounts();
    renderPreview(message.image);
    return;
  }
  if (message.type === "received") {
    received = message.received;
    upsertEntry(
      message.groupId,
      message.groupLabel,
      message.objectId,
      message.image,
    );
    renderCounts();
    renderMessages();
  }
}

async function postJson(path: string, body: unknown): Promise<AuthResponse> {
  const response = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  const result = (await response.json()) as AuthResponse;
  if (!response.ok) {
    throw new Error(result.error ?? `request failed (${response.status})`);
  }
  return result;
}

subscribeAnonymousButton.addEventListener("click", () => {
  pending = true;
  renderAuthControls();
  setResult(subscribeResultEl, false, "Trying without a token...");
  void (async () => {
    try {
      const result = await postJson("/api/lessons/5/subscribe", {
        mode: "anonymous",
      });
      setResult(
        subscribeResultEl,
        result.ok,
        result.ok ? "Unexpectedly accepted" : (result.error ?? "UNAUTHORIZED"),
      );
    } catch (error) {
      setResult(
        subscribeResultEl,
        false,
        error instanceof Error ? error.message : String(error),
      );
    } finally {
      pending = false;
      renderAuthControls();
    }
  })();
});

subscribeValidButton.addEventListener("click", () => {
  pending = true;
  renderAuthControls();
  setResult(subscribeResultEl, false, "Subscribing with subscribe token...");
  void (async () => {
    try {
      const result = await postJson("/api/lessons/5/subscribe", {
        mode: "subscribe-token",
      });
      if (!result.ok) {
        throw new Error(result.error ?? "UNAUTHORIZED");
      }
      subscribed = true;
      setResult(subscribeResultEl, true, "Authorized: subscribe scope accepted");
    } catch (error) {
      setResult(
        subscribeResultEl,
        false,
        error instanceof Error ? error.message : String(error),
      );
    } finally {
      pending = false;
      renderAuthControls();
      renderMessages();
    }
  })();
});

publishWrongButton.addEventListener("click", () => {
  pending = true;
  renderAuthControls();
  setResult(publishResultEl, false, "Trying publish with subscribe token...");
  void (async () => {
    try {
      const result = await postJson("/api/lessons/5/publish", {
        mode: "subscribe-token",
      });
      setResult(
        publishResultEl,
        result.ok,
        result.ok ? "Unexpectedly accepted" : (result.error ?? "UNAUTHORIZED"),
      );
    } catch (error) {
      setResult(
        publishResultEl,
        false,
        error instanceof Error ? error.message : String(error),
      );
    } finally {
      pending = false;
      renderAuthControls();
    }
  })();
});

publishValidButton.addEventListener("click", () => {
  pending = true;
  renderAuthControls();
  setResult(publishResultEl, false, "Publishing with publish token...");
  void (async () => {
    try {
      const result = await postJson("/api/lessons/5/publish", {
        mode: "publish-token",
      });
      if (!result.ok) {
        throw new Error(result.error ?? "UNAUTHORIZED");
      }
      setResult(
        publishResultEl,
        true,
        `Authorized: published G${result.groupLabel ?? "?"}`,
      );
    } catch (error) {
      setResult(
        publishResultEl,
        false,
        error instanceof Error ? error.message : String(error),
      );
    } finally {
      pending = false;
      renderAuthControls();
    }
  })();
});

const events = new EventSource("/api/lessons/5/events");
events.onmessage = (event) => {
  handleEvent(JSON.parse(event.data) as ServerEvent);
};
events.onerror = () => {
  setRelayState(false);
  relayStateEl.textContent = "reconnecting...";
};

setRelayState(false);
renderCounts();
renderPreview(undefined);
renderAuthControls();
renderMessages();
