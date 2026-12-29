import { renderLessonNav } from "./shared.js";

type SubscriberId = "A" | "B";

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

interface StatusEvent {
  type: "status";
  relay: string;
  connected: boolean;
  joined: boolean;
  groupsPublished: number;
  objectsPublished: number;
  received: Record<SubscriberId, number>;
  groups: GroupRecord[];
  firstGroup: GroupRecord | null;
  history: ObjectDelivery[];
}

interface PublishedEvent {
  type: "published";
  groupId: number;
  groupLabel: number;
  objectCount: number;
  groupsPublished: number;
  objectsPublished: number;
  received: Record<SubscriberId, number>;
  groups: GroupRecord[];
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
  text: string;
  subscriber: SubscriberId;
  deliveredTo: SubscriberId[];
  received: Record<SubscriberId, number>;
}

interface FetchedEvent {
  type: "fetched";
  groupId: number;
  groupLabel: number;
  objectCount: number;
  objects: ObjectDelivery[];
  received: Record<SubscriberId, number>;
}

type ServerEvent =
  | StatusEvent
  | PublishedEvent
  | JoinedEvent
  | ReceivedEvent
  | FetchedEvent;

const SUBSCRIBERS: SubscriberId[] = ["A", "B"];
const MAX_GROUP_OBJECTS = 8;

const form = document.getElementById("publish-form") as HTMLFormElement;
const input = document.getElementById("group-input") as HTMLTextAreaElement;
const sendButton = document.getElementById("send-button") as HTMLButtonElement;
const errorEl = document.getElementById("publish-error")!;
const groupsPublishedEl = document.getElementById("groups-published")!;
const objectsPublishedEl = document.getElementById("objects-published")!;
const lastGroupEl = document.getElementById("last-group")!;
const relayStateEl = document.getElementById("relay-state")!;
const relayDot = document.getElementById("relay-dot")!;
const relayAddressEl = document.getElementById("relay-address")!;
const relayGroupsEl = document.getElementById("relay-groups")!;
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

let deliveryHistory: ObjectDelivery[] = [];
let groups: GroupRecord[] = [];
let joined = false;

renderLessonNav(window.location.pathname);

function setRelayState(connected: boolean, address?: string): void {
  relayStateEl.textContent = connected ? "connected" : "starting...";
  relayStateEl.classList.toggle("online", connected);
  relayDot.classList.toggle("online", connected);
  if (address) relayAddressEl.textContent = address;
}

function renderCounts(
  groupsPublished: number,
  objectsPublished: number,
  received: Record<SubscriberId, number>,
): void {
  groupsPublishedEl.textContent = String(groupsPublished);
  objectsPublishedEl.textContent = String(objectsPublished);
  for (const id of SUBSCRIBERS) {
    receivedEls[id].textContent = String(received[id]);
  }
}

function renderGroups(): void {
  if (groups.length === 0) {
    relayGroupsEl.textContent = "No groups published yet.";
    return;
  }
  relayGroupsEl.textContent = `Published groups: ${groups
    .map((group) => `G${group.groupLabel} (${group.objectCount})`)
    .join(", ")}`;
}

function renderControls(): void {
  joinButton.disabled = joined;
  joinButton.textContent = joined ? "Joined" : "Join late";
  joinStatusEl.textContent = joined
    ? "Subscriber B joined after earlier groups."
    : "Subscriber B is not subscribed yet.";
  const firstGroup = groups[0];
  fetchButton.disabled = !joined || !firstGroup;
  fetchButton.textContent = firstGroup
    ? `Fetch cached G${firstGroup.groupLabel}`
    : "Fetch cached group";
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
        empty.textContent = "Joined late. Waiting for new Objects...";
      } else {
        empty.textContent = "Waiting for a group...";
      }
      list.replaceChildren(empty);
      continue;
    }
    list.replaceChildren(
      ...entries.map((entry) => {
        const item = document.createElement("li");
        const tag = document.createElement("span");
        tag.className = "object-tag";
        tag.textContent = `G${entry.groupLabel} · O${entry.objectId}`;
        const text = document.createElement("span");
        text.className = "message-text";
        text.textContent = entry.text;
        item.append(tag, text);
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
  text: string,
): ObjectDelivery {
  let entry = deliveryHistory.find(
    (item) => item.groupId === groupId && item.objectId === objectId,
  );
  if (!entry) {
    entry = { groupId, groupLabel, objectId, text, deliveredTo: [] };
    deliveryHistory.push(entry);
    deliveryHistory.sort(
      (a, b) => a.groupId - b.groupId || a.objectId - b.objectId,
    );
    if (deliveryHistory.length > 50) deliveryHistory.shift();
  }
  return entry;
}

function addDelivered(entry: ObjectDelivery, subscribers: SubscriberId[]): void {
  for (const id of subscribers) {
    if (!entry.deliveredTo.includes(id)) entry.deliveredTo.push(id);
  }
}

function handleEvent(message: ServerEvent): void {
  if (message.type === "status") {
    joined = message.joined;
    groups = message.groups;
    deliveryHistory = message.history;
    setRelayState(message.connected, message.relay);
    renderCounts(message.groupsPublished, message.objectsPublished, message.received);
    const last = groups.at(-1);
    lastGroupEl.textContent = last
      ? `Last group: G${last.groupLabel} (${last.objectCount} object${
          last.objectCount === 1 ? "" : "s"
        })`
      : "";
    renderGroups();
    renderControls();
    renderMessages();
    return;
  }
  if (message.type === "published") {
    groups = message.groups;
    renderCounts(message.groupsPublished, message.objectsPublished, message.received);
    lastGroupEl.textContent = `Last group: G${message.groupLabel} (${message.objectCount} object${
      message.objectCount === 1 ? "" : "s"
    })`;
    renderGroups();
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
      message.text,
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
        object.text,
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

form.addEventListener("submit", (event) => {
  event.preventDefault();
  const objects = input.value
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
  if (objects.length === 0) {
    errorEl.textContent = "Add at least one message (one per line).";
    return;
  }
  if (objects.length > MAX_GROUP_OBJECTS) {
    errorEl.textContent = `Use at most ${MAX_GROUP_OBJECTS} lines per group.`;
    return;
  }
  sendButton.disabled = true;
  errorEl.textContent = "";
  void (async () => {
    try {
      const response = await fetch("/api/lessons/3/publish", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ objects }),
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

joinButton.addEventListener("click", () => {
  joinButton.disabled = true;
  const previousStatus = joinStatusEl.textContent;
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
    if (joinStatusEl.textContent === "Joining...") {
      joinStatusEl.textContent = previousStatus;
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
renderCounts(0, 0, { A: 0, B: 0 });
renderGroups();
renderControls();
renderMessages();
