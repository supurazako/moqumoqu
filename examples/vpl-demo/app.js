/* Blockly prototype for the WebSocket -> MOQT bridge. */
(function () {
  "use strict";

  const bridgeHost = window.location.hostname || "127.0.0.1";
  const bridgeProtocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  const pageToken = new URLSearchParams(window.location.search).get("token") || "";
  const BRIDGE_URL =
    bridgeProtocol +
    "//" +
    bridgeHost +
    ":9001" +
    (pageToken ? "/?token=" + encodeURIComponent(pageToken) : "/");
  const connectionLabel = document.getElementById("connection");
  const messageLabel = document.getElementById("message");
  const runButton = document.getElementById("run");
  const stopButton = document.getElementById("stop");

  if (typeof Blockly === "undefined") {
    messageLabel.textContent = "Blockly failed to load (needs network access to unpkg.com)";
    return;
  }

  const blockDefinitions = [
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
    kind: "flyoutToolbox",
    contents: [
      { kind: "block", type: "vpl_show_text" },
      { kind: "block", type: "vpl_clear" },
      { kind: "block", type: "vpl_wait" },
      { kind: "block", type: "vpl_repeat" },
      { kind: "block", type: "vpl_on_event" },
      { kind: "block", type: "vpl_show_event_value" },
    ],
  };

  const workspace = Blockly.inject("blocklyDiv", {
    toolbox: toolbox,
    grid: { spacing: 20, length: 3, colour: "#dbeafe", snap: true },
    zoom: { controls: true, wheel: true, startScale: 1.1 },
    trashcan: true,
    move: { scrollbars: true, drag: true, wheel: true },
  });

  function addInitialBlocks() {
    const hello = workspace.newBlock("vpl_show_text");
    hello.initSvg();
    hello.render();
    const wait = workspace.newBlock("vpl_wait");
    wait.initSvg();
    wait.render();
    const clear = workspace.newBlock("vpl_clear");
    clear.initSvg();
    clear.render();
    hello.nextConnection.connect(wait.previousConnection);
    wait.nextConnection.connect(clear.previousConnection);
    hello.moveBy(40, 40);

    const onEvent = workspace.newBlock("vpl_on_event");
    onEvent.initSvg();
    onEvent.render();
    const eventText = workspace.newBlock("vpl_show_text");
    eventText.setFieldValue("Button A pressed", "TEXT");
    eventText.initSvg();
    eventText.render();
    const eventValue = workspace.newBlock("vpl_show_event_value");
    eventValue.initSvg();
    eventValue.render();
    onEvent.nextConnection.connect(eventText.previousConnection);
    eventText.nextConnection.connect(eventValue.previousConnection);
    onEvent.moveBy(40, 260);

    const onTouch = workspace.newBlock("vpl_on_event");
    onTouch.setFieldValue("touch", "EVENT");
    onTouch.initSvg();
    onTouch.render();
    const touchText = workspace.newBlock("vpl_show_text");
    touchText.setFieldValue("Tab5 touch", "TEXT");
    touchText.initSvg();
    touchText.render();
    const touchValue = workspace.newBlock("vpl_show_event_value");
    touchValue.initSvg();
    touchValue.render();
    onTouch.nextConnection.connect(touchText.previousConnection);
    touchText.nextConnection.connect(touchValue.previousConnection);
    onTouch.moveBy(40, 520);
  }
  addInitialBlocks();

  let socket = null;
  let pendingAck = null;
  let eventQueue = Promise.resolve();
  let lastEventValue = "";

  function setConnection(text, ok) {
    connectionLabel.textContent = "bridge: " + text;
    connectionLabel.style.color = ok ? "#bbf7d0" : "#fecaca";
  }

  function connect() {
    setConnection("connecting...", false);
    socket = new WebSocket(BRIDGE_URL);
    socket.onopen = () => setConnection("connected", true);
    socket.onmessage = (event) => {
      const text = String(event.data);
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
      if (!pendingAck) {
        messageLabel.textContent = text;
        return;
      }
      const pending = pendingAck;
      pendingAck = null;
      clearTimeout(pending.timer);
      if (text.startsWith("error:")) {
        pending.reject(new Error(text));
      } else {
        pending.resolve(text);
      }
    };
    socket.onclose = () => {
      setConnection("disconnected (retrying)", false);
      if (pendingAck) {
        const pending = pendingAck;
        pendingAck = null;
        clearTimeout(pending.timer);
        pending.reject(new Error("bridge connection closed"));
      }
      setTimeout(connect, 2000);
    };
    socket.onerror = () => {
      setConnection("error", false);
    };
  }
  connect();

  function sendCommand(command) {
    return new Promise((resolve, reject) => {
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
      socket.send(command);
    });
  }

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

  async function runBlock(block) {
    while (block && !stopRequested) {
      switch (block.type) {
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
        if (block.type === "vpl_on_event") {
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
