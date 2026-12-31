/* Browser Blockly prototype for the Moqumoqu VPL bridge. */
(function () {
  "use strict";

  const pageParams = new URLSearchParams(window.location.search);
  const pageToken = pageParams.get("token") || "";

  function bridgeUrlFromPage() {
    const bridge = pageParams.get("bridge");
    if (bridge) {
      const raw = bridge.includes("://")
        ? bridge
        : (window.location.protocol === "https:" ? "wss://" : "ws://") + bridge;
      const url = new URL(raw);
      if (pageToken && !url.searchParams.has("token")) {
        url.searchParams.set("token", pageToken);
      }
      return url.toString();
    }
    const host = window.location.hostname || "127.0.0.1";
    const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
    return protocol + "//" + host + ":9001" +
      (pageToken ? "/?token=" + encodeURIComponent(pageToken) : "/");
  }

  const BRIDGE_URL = bridgeUrlFromPage();
  const connectionLabel = document.getElementById("connection");
  const messageLabel = document.getElementById("message");
  const messagesList = document.getElementById("messages");
  const runButton = document.getElementById("run");
  const stopButton = document.getElementById("stop");

  if (typeof Blockly === "undefined") {
    messageLabel.textContent = "Blockly failed to load (needs network access to unpkg.com)";
    return;
  }

  const blockDefinitions = [
    {
      type: "vpl_publish",
      message0: "publish namespace %1 track %2 text %3",
      args0: [
        { type: "field_input", name: "NAMESPACE", text: "moqumoqu" },
        { type: "field_input", name: "TRACK", text: "vpl" },
        { type: "field_input", name: "TEXT", text: "Hello MOQ from VPL" },
      ],
      previousStatement: null,
      nextStatement: null,
      colour: 270,
      tooltip: "Publish a text message to a MOQT track",
    },
    {
      type: "vpl_subscribe",
      message0: "subscribe namespace %1 track %2",
      args0: [
        { type: "field_input", name: "NAMESPACE", text: "moqumoqu" },
        { type: "field_input", name: "TRACK", text: "vpl" },
      ],
      previousStatement: null,
      nextStatement: null,
      colour: 270,
      tooltip: "Subscribe to a MOQT track",
    },
    {
      type: "vpl_on_message",
      message0: "when message arrives on namespace %1 track %2",
      args0: [
        { type: "field_input", name: "NAMESPACE", text: "moqumoqu" },
        { type: "field_input", name: "TRACK", text: "vpl" },
      ],
      nextStatement: null,
      colour: 270,
      tooltip: "Run the blocks below when a matching message arrives",
    },
    {
      type: "vpl_show_received",
      message0: "show received message",
      previousStatement: null,
      nextStatement: null,
      colour: 270,
      tooltip: "Show the latest received message in the status bar",
    },
    {
      type: "vpl_show_text",
      message0: "show text %1",
      args0: [
        { type: "field_input", name: "TEXT", text: "Hello M5Stack" },
      ],
      previousStatement: null,
      nextStatement: null,
      colour: 200,
      tooltip: "Send a text command to the M5Stack display",
    },
    {
      type: "vpl_clear",
      message0: "clear screen",
      previousStatement: null,
      nextStatement: null,
      colour: 20,
      tooltip: "Clear the M5Stack display",
    },
    {
      type: "vpl_wait",
      message0: "wait %1 seconds",
      args0: [
        {
          type: "field_number",
          name: "SECONDS",
          value: 1,
          min: 0,
          max: 10,
          precision: 0.5,
        },
      ],
      previousStatement: null,
      nextStatement: null,
      colour: 300,
      tooltip: "Wait before running the next block",
    },
    {
      type: "vpl_repeat",
      message0: "repeat %1 times %2",
      args0: [
        {
          type: "field_number",
          name: "TIMES",
          value: 3,
          min: 1,
          max: 20,
          precision: 1,
        },
        { type: "input_statement", name: "DO" },
      ],
      previousStatement: null,
      nextStatement: null,
      colour: 120,
      tooltip: "Repeat the blocks inside",
    },
    {
      type: "vpl_on_event",
      message0: "when device event %1",
      args0: [
        { type: "field_input", name: "EVENT", text: "button_a" },
      ],
      nextStatement: null,
      colour: 330,
      tooltip: "Run the blocks below when the device sends this event",
    },
    {
      type: "vpl_show_event_value",
      message0: "show event value",
      previousStatement: null,
      nextStatement: null,
      colour: 330,
      tooltip: "Send the latest device event value to the M5Stack display",
    },
  ];
  Blockly.common.defineBlocksWithJsonArray(blockDefinitions);

  const toolbox = {
    kind: "categoryToolbox",
    contents: [
      {
        kind: "category",
        name: "MOQ",
        colour: "270",
        contents: [
          { kind: "block", type: "vpl_publish" },
          { kind: "block", type: "vpl_subscribe" },
          { kind: "block", type: "vpl_on_message" },
          { kind: "block", type: "vpl_show_received" },
        ],
      },
      {
        kind: "category",
        name: "M5Stack display",
        colour: "200",
        contents: [
          { kind: "block", type: "vpl_show_text" },
          { kind: "block", type: "vpl_clear" },
          { kind: "block", type: "vpl_show_event_value" },
        ],
      },
      {
        kind: "category",
        name: "Device events",
        colour: "330",
        contents: [
          { kind: "block", type: "vpl_on_event" },
        ],
      },
      {
        kind: "category",
        name: "Control",
        colour: "120",
        contents: [
          { kind: "block", type: "vpl_wait" },
          { kind: "block", type: "vpl_repeat" },
        ],
      },
    ],
  };

  const workspace = Blockly.inject("blocklyDiv", {
    toolbox: toolbox,
    grid: { spacing: 20, length: 3, colour: "#dbeafe", snap: true },
    zoom: { controls: true, wheel: true, startScale: 1.1 },
    trashcan: true,
    move: { scrollbars: true, drag: true, wheel: true },
  });

  function addBlock(type, x, y, fields) {
    const block = workspace.newBlock(type);
    block.initSvg();
    block.render();
    if (fields) {
      for (const [name, value] of Object.entries(fields)) {
        block.setFieldValue(value, name);
      }
    }
    block.moveBy(x, y);
    return block;
  }

  function addInitialBlocks() {
    addBlock("vpl_subscribe", 40, 40, {
      NAMESPACE: "moqumoqu",
      TRACK: "vpl",
    });
    addBlock("vpl_publish", 40, 150, {
      NAMESPACE: "moqumoqu",
      TRACK: "vpl",
      TEXT: "Hello MOQ from VPL",
    });

    const onMessage = addBlock("vpl_on_message", 0, 0, {
      NAMESPACE: "moqumoqu",
      TRACK: "vpl",
    });
    const showReceived = addBlock("vpl_show_received", 0, 0);
    onMessage.nextConnection.connect(showReceived.previousConnection);
    onMessage.moveBy(40, 290);
  }
  addInitialBlocks();

  let socket = null;
  let pendingAck = null;
  let commandQueue = Promise.resolve();
  let eventQueue = Promise.resolve();
  let messageQueue = Promise.resolve();
  let lastEventValue = "";
  let currentMessage = "";
  const activeSubscriptions = new Map();

  function subscriptionKey(namespace, track) {
    return namespace + "\u0000" + track;
  }

  function setConnection(text, ok) {
    connectionLabel.textContent = "bridge: " + text;
    connectionLabel.style.color = ok ? "#bbf7d0" : "#fecaca";
  }

  function settlePending(error, value) {
    if (!pendingAck) {
      return false;
    }
    const pending = pendingAck;
    pendingAck = null;
    clearTimeout(pending.timer);
    if (error) {
      pending.reject(error);
    } else {
      pending.resolve(value);
    }
    return true;
  }

  function appendMessage(namespace, track, text) {
    const item = document.createElement("li");
    const source = document.createElement("span");
    source.className = "source";
    source.textContent = namespace + " / " + track;
    const body = document.createElement("span");
    body.textContent = text;
    item.append(source, body);
    messagesList.appendChild(item);
    while (messagesList.children.length > 50) {
      messagesList.removeChild(messagesList.firstChild);
    }
    messagesList.scrollTop = messagesList.scrollHeight;
  }

  function handleSocketMessage(text) {
    if (text.startsWith("event:")) {
      const raw = text.slice("event:".length);
      const separator = raw.indexOf("=");
      const name = separator >= 0 ? raw.slice(0, separator) : raw;
      const value = separator >= 0 ? raw.slice(separator + 1) : "";
      lastEventValue = value;
      messageLabel.textContent = value
        ? "event: " + name + " = " + value
        : "event: " + name;
      eventQueue = eventQueue
        .then(() => handleDeviceEvent(name))
        .catch((error) => {
          messageLabel.textContent = "Error: " + error.message;
        });
      return;
    }
    if (text.startsWith("{")) {
      let data;
      try {
        data = JSON.parse(text);
      } catch (_error) {
        messageLabel.textContent = "Invalid bridge message";
        return;
      }
      if (data && data.type === "message") {
        handleIncomingMessage(data);
        return;
      }
      if (data && data.type === "subscription_closed") {
        messageLabel.textContent = "Subscription closed; reconnect or Run again";
        return;
      }
      if (data && (data.type === "ack" || data.type === "error")) {
        if (data.type === "error") {
          const error = new Error(data.error || "bridge error");
          if (!settlePending(error)) {
            messageLabel.textContent = "Error: " + error.message;
          }
        } else {
          settlePending(null, data);
        }
        return;
      }
    }
    if (settlePending(null, text)) {
      return;
    }
    if (text.startsWith("error:")) {
      messageLabel.textContent = "Error: " + text.slice("error:".length).trim();
    } else {
      messageLabel.textContent = text;
    }
  }

  function connect() {
    setConnection("connecting...", false);
    socket = new WebSocket(BRIDGE_URL);
    socket.onopen = () => {
      setConnection("connected", true);
      resubscribeAll();
    };
    socket.onmessage = (event) => handleSocketMessage(String(event.data));
    socket.onclose = () => {
      setConnection("disconnected (retrying)", false);
      settlePending(new Error("bridge connection closed"));
      setTimeout(connect, 2000);
    };
    socket.onerror = () => {
      setConnection("error", false);
    };
  }

  function enqueueCommand(task) {
    const result = commandQueue.then(task, task);
    commandQueue = result.catch(() => {});
    return result;
  }

  function sendRaw(payload) {
    return enqueueCommand(
      () =>
        new Promise((resolve, reject) => {
          if (!socket || socket.readyState !== WebSocket.OPEN) {
            reject(new Error("bridge is not connected"));
            return;
          }
          const timer = setTimeout(() => {
            if (pendingAck && pendingAck.reject === reject) {
              pendingAck = null;
            }
            reject(new Error("bridge reply timed out"));
          }, 5000);
          pendingAck = { resolve, reject, timer };
          socket.send(payload);
        })
    );
  }

  function sendCommand(command) {
    return sendRaw(command).then((reply) => {
      if (typeof reply === "string" && reply.startsWith("error:")) {
        throw new Error(reply.slice("error:".length).trim());
      }
      return reply;
    });
  }

  function sendJson(message) {
    return sendRaw(JSON.stringify(message));
  }

  async function resubscribeAll() {
    for (const subscription of activeSubscriptions.values()) {
      try {
        await sendJson({
          type: "subscribe",
          namespace: subscription.namespace,
          track: subscription.track,
        });
      } catch (error) {
        console.warn("resubscribe failed:", error.message);
      }
    }
  }

  connect();

  let running = false;
  let stopRequested = false;

  function sleep(ms) {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  async function waitWithStop(seconds) {
    const deadline = Date.now() + Math.max(0, seconds) * 1000;
    while (Date.now() < deadline && !stopRequested) {
      await sleep(Math.min(100, deadline - Date.now()));
    }
  }

  function field(block, name) {
    return String(block.getFieldValue(name) || "").trim();
  }

  async function runBlock(block) {
    while (block && !stopRequested) {
      switch (block.type) {
        case "vpl_publish": {
          const namespace = field(block, "NAMESPACE");
          const track = field(block, "TRACK");
          const text = String(block.getFieldValue("TEXT") ?? "");
          await sendJson({ type: "publish", namespace, track, text });
          messageLabel.textContent = "published to " + namespace + "/" + track;
          break;
        }
        case "vpl_subscribe": {
          const namespace = field(block, "NAMESPACE");
          const track = field(block, "TRACK");
          await sendJson({ type: "subscribe", namespace, track });
          activeSubscriptions.set(subscriptionKey(namespace, track), {
            namespace,
            track,
          });
          messageLabel.textContent = "subscribed to " + namespace + "/" + track;
          break;
        }
        case "vpl_show_received": {
          messageLabel.textContent = currentMessage
            ? "Received: " + currentMessage
            : "(no message yet)";
          break;
        }
        case "vpl_show_text": {
          const text = block.getFieldValue("TEXT");
          const reply = await sendCommand("text " + text);
          messageLabel.textContent = reply;
          break;
        }
        case "vpl_clear": {
          const reply = await sendCommand("clear");
          messageLabel.textContent = reply;
          break;
        }
        case "vpl_show_event_value": {
          const reply = await sendCommand(
            "text " + (lastEventValue || "(no value)")
          );
          messageLabel.textContent = reply;
          break;
        }
        case "vpl_wait": {
          const seconds = Number(block.getFieldValue("SECONDS"));
          await waitWithStop(seconds);
          break;
        }
        case "vpl_repeat": {
          const times = Math.max(1, Math.floor(Number(block.getFieldValue("TIMES"))));
          for (let i = 0; i < times && !stopRequested; i += 1) {
            await runBlock(block.getInputTargetBlock("DO"));
          }
          break;
        }
        default:
          break;
      }
      block = block.getNextBlock();
    }
  }

  async function handleDeviceEvent(name) {
    const handlers = workspace.getTopBlocks(true).filter(
      (block) =>
        block.type === "vpl_on_event" &&
        String(block.getFieldValue("EVENT") || "").trim() === name
    );
    if (handlers.length === 0) {
      messageLabel.textContent = "No handler for event: " + name;
      return;
    }
    stopRequested = false;
    for (const handler of handlers) {
      await runBlock(handler.getNextBlock());
    }
    messageLabel.textContent = lastEventValue
      ? "Event handled: " + name + " = " + lastEventValue
      : "Event handled: " + name;
  }

  function handleIncomingMessage(data) {
    const namespace = String(data.namespace ?? "");
    const track = String(data.track ?? "");
    const text = String(data.text ?? "");
    currentMessage = text;
    appendMessage(namespace, track, text);
    messageLabel.textContent = "[" + namespace + "/" + track + "] " + text;
    messageQueue = messageQueue
      .then(async () => {
        const handlers = workspace.getTopBlocks(true).filter(
          (block) =>
            block.type === "vpl_on_message" &&
            field(block, "NAMESPACE") === namespace &&
            field(block, "TRACK") === track
        );
        if (handlers.length === 0) {
          return;
        }
        stopRequested = false;
        for (const handler of handlers) {
          await runBlock(handler.getNextBlock());
        }
      })
      .catch((error) => {
        messageLabel.textContent = "Error: " + error.message;
      });
  }

  async function runWorkspace() {
    if (running) {
      return;
    }
    running = true;
    stopRequested = false;
    runButton.disabled = true;
    stopButton.disabled = false;
    messageLabel.textContent = "Running...";
    try {
      for (const block of workspace.getTopBlocks(true)) {
        if (stopRequested) {
          break;
        }
        if (block.type === "vpl_on_event" || block.type === "vpl_on_message") {
          continue;
        }
        await runBlock(block);
      }
      messageLabel.textContent = stopRequested ? "Stopped" : "Done";
    } catch (error) {
      messageLabel.textContent = "Error: " + error.message;
    } finally {
      running = false;
      runButton.disabled = false;
      stopButton.disabled = true;
    }
  }

  runButton.addEventListener("click", runWorkspace);
  stopButton.addEventListener("click", () => {
    stopRequested = true;
  });
})();
