import { renderLessonNav } from "./shared.js";

type SubscriberId = "A" | "B";

interface DeliveryEntry {
  id: number;
  text: string;
  deliveredTo: SubscriberId[];
}

interface StatusEvent {
  type: "status";
  relay: string;
  connected: boolean;
  published: number;
  received: Record<SubscriberId, number>;
  history: DeliveryEntry[];
}

interface PublishedEvent {
  type: "published";
  id: number;
  text: string;
  groupId: number;
  published: number;
  received: Record<SubscriberId, number>;
  deliveredTo: SubscriberId[];
}

interface ReceivedEvent {
  type: "received";
  id: number | null;
  subscriber: SubscriberId;
  text: string;
  deliveredTo: SubscriberId[];
  received: Record<SubscriberId, number>;
}

type ServerEvent = StatusEvent | PublishedEvent | ReceivedEvent;

const SUBSCRIBERS: SubscriberId[] = ["A", "B"];

const form = document.getElementById("publish-form") as HTMLFormElement;
const input = document.getElementById("message-input") as HTMLInputElement;
const sendButton = document.getElementById("send-button") as HTMLButtonElement;
const errorEl = document.getElementById("publish-error")!;
const publishedEl = document.getElementById("published")!;
const relayStateEl = document.getElementById("relay-state")!;
const relayDot = document.getElementById("relay-dot")!;
const relayAddressEl = document.getElementById("relay-address")!;

const receivedEls: Record<SubscriberId, HTMLElement> = {
  A: document.getElementById("received-A")!,
  B: document.getElementById("received-B")!,
};
const messageLists: Record<SubscriberId, HTMLUListElement> = {
  A: document.getElementById("messages-A") as HTMLUListElement,
  B: document.getElementById("messages-B") as HTMLUListElement,
};

let deliveryHistory: DeliveryEntry[] = [];

renderLessonNav(window.location.pathname);

function setRelayState(connected: boolean, address?: string): void {
  relayStateEl.textContent = connected ? "connected" : "starting...";
  relayStateEl.classList.toggle("online", connected);
  relayDot.classList.toggle("online", connected);
  if (address) relayAddressEl.textContent = address;
}

function renderCounts(published: number, received: Record<SubscriberId, number>): void {
  publishedEl.textContent = String(published);
  for (const id of SUBSCRIBERS) {
    receivedEls[id].textContent = String(received[id]);
  }
}

function renderMessages(): void {
  for (const id of SUBSCRIBERS) {
    const list = messageLists[id];
    const entries = deliveryHistory.filter((entry) => entry.deliveredTo.includes(id));
    if (entries.length === 0) {
      const empty = document.createElement("li");
      empty.className = "empty";
      empty.textContent = "Waiting for a message...";
      list.replaceChildren(empty);
      continue;
    }
    list.replaceChildren(
      ...entries.map((entry) => {
        const item = document.createElement("li");
        const text = document.createElement("span");
        text.className = "message-text";
        text.textContent = entry.text;
        const idEl = document.createElement("span");
        idEl.className = "message-id";
        idEl.textContent = `#${entry.id}`;
        item.append(text, idEl);
        return item;
      }),
    );
    list.scrollTop = list.scrollHeight;
  }
}

function upsertEntry(id: number, text: string): DeliveryEntry {
  let entry = deliveryHistory.find((item) => item.id === id);
  if (!entry) {
    entry = { id, text, deliveredTo: [] };
    deliveryHistory.push(entry);
    deliveryHistory.sort((a, b) => a.id - b.id);
    if (deliveryHistory.length > 20) deliveryHistory.shift();
  }
  return entry;
}

function addDelivered(entry: DeliveryEntry, subscribers: SubscriberId[]): void {
  for (const id of subscribers) {
    if (!entry.deliveredTo.includes(id)) entry.deliveredTo.push(id);
  }
}

function handleEvent(message: ServerEvent): void {
  if (message.type === "status") {
    deliveryHistory = message.history;
    setRelayState(message.connected, message.relay);
    renderCounts(message.published, message.received);
    renderMessages();
    return;
  }
  if (message.type === "published") {
    const entry = upsertEntry(message.id, message.text);
    addDelivered(entry, message.deliveredTo);
    renderCounts(message.published, message.received);
    renderMessages();
    return;
  }
  if (message.type === "received") {
    const entryId = message.id ?? (deliveryHistory.at(-1)?.id ?? 0);
    const entry = upsertEntry(entryId, message.text);
    addDelivered(entry, [...message.deliveredTo, message.subscriber]);
    renderMessages();
    for (const id of SUBSCRIBERS) {
      receivedEls[id].textContent = String(message.received[id]);
    }
  }
}

form.addEventListener("submit", (event) => {
  event.preventDefault();
  const text = input.value.trim();
  if (!text) {
    errorEl.textContent = "Type a message first.";
    return;
  }
  sendButton.disabled = true;
  errorEl.textContent = "";
  void (async () => {
    try {
      const response = await fetch("/api/lessons/1/publish", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ text }),
      });
      const result = (await response.json()) as { ok: boolean; error?: string };
      if (!response.ok || !result.ok) {
        throw new Error(result.error ?? `publish failed (${response.status})`);
      }
    } catch (error) {
      errorEl.textContent = error instanceof Error ? error.message : String(error);
    } finally {
      sendButton.disabled = false;
      input.focus();
    }
  })();
});

const events = new EventSource("/api/lessons/1/events");
events.onmessage = (event) => {
  handleEvent(JSON.parse(event.data) as ServerEvent);
};
events.onerror = () => {
  setRelayState(false);
  relayStateEl.textContent = "reconnecting...";
};

setRelayState(false);
renderCounts(0, { A: 0, B: 0 });
renderMessages();
