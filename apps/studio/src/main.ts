declare const Blockly: any;

interface RunOutputMessage {
  type?: string;
  text?: unknown;
}

const STORAGE_KEY = "moqumoqu-studio-project-v1";
const ORDER_ATOMIC = 0;
const ORDER_NONE = 99;

function byId<T extends HTMLElement>(id: string): T {
  const element = document.getElementById(id);
  if (!element) {
    throw new Error("Missing element: #" + id);
  }
  return element as T;
}

function bridgeUrlFromPage(): string {
  const params = new URLSearchParams(window.location.search);
  const token = params.get("token") || "";
  const bridge = params.get("bridge");
  if (bridge) {
    const raw = bridge.includes("://")
      ? bridge
      : (window.location.protocol === "https:" ? "wss://" : "ws://") + bridge;
    const url = new URL(raw);
    if (token && !url.searchParams.has("token")) {
      url.searchParams.set("token", token);
    }
    return url.toString();
  }
  const host = window.location.hostname || "127.0.0.1";
  const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  return protocol + "//" + host + ":9001/" +
    (token ? "?token=" + encodeURIComponent(token) : "");
}

function displayBridgeUrl(url: string): string {
  try {
    const parsed = new URL(url);
    parsed.searchParams.delete("token");
    return parsed.toString();
  } catch {
    return url;
  }
}

const BRIDGE_URL = bridgeUrlFromPage();
const bridgeTarget = byId<HTMLElement>("bridgeTarget");
const outputElement = byId<HTMLDivElement>("output");
const codeElement = byId<HTMLPreElement>("code");
const runtimeStatus = byId<HTMLSpanElement>("runtimeStatus");
const runtimeHost = byId<HTMLDivElement>("runtimeHost");
const runButton = byId<HTMLButtonElement>("run");
const stopButton = byId<HTMLButtonElement>("stop");
const newButton = byId<HTMLButtonElement>("newProject");
const saveButton = byId<HTMLButtonElement>("saveProject");
const loadButton = byId<HTMLButtonElement>("loadProject");
const loadFileInput = byId<HTMLInputElement>("loadFile");

bridgeTarget.textContent = displayBridgeUrl(BRIDGE_URL);
bridgeTarget.title = displayBridgeUrl(BRIDGE_URL);

if (typeof Blockly === "undefined") {
  outputElement.textContent = "Blockly failed to load.";
  throw new Error("Blockly failed to load");
}

const jsGenerator = Blockly.JavaScript?.javascriptGenerator || Blockly.JavaScript;
if (!jsGenerator) {
  outputElement.textContent = "Blockly JavaScript generator failed to load.";
  throw new Error("Blockly JavaScript generator failed to load");
}

const blockDefinitions = [
  {
    type: "studio_publish",
    message0: "publish namespace %1 track %2 text %3",
    args0: [
      { type: "field_input", name: "NAMESPACE", text: "moqumoqu" },
      { type: "field_input", name: "TRACK", text: "vpl" },
      { type: "field_input", name: "TEXT", text: "Hello MOQ from Studio" },
    ],
    previousStatement: null,
    nextStatement: null,
    colour: 270,
    tooltip: "Publish a text Object to a MOQT track",
  },
  {
    type: "studio_subscribe",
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
    type: "studio_on_message",
    message0: "when message arrives on namespace %1 track %2 %3",
    args0: [
      { type: "field_input", name: "NAMESPACE", text: "moqumoqu" },
      { type: "field_input", name: "TRACK", text: "vpl" },
      { type: "input_statement", name: "DO" },
    ],
    colour: 270,
    tooltip: "Run these blocks when a matching message arrives",
  },
  {
    type: "studio_say",
    message0: "say %1",
    args0: [
      { type: "input_value", name: "VALUE", check: "String" },
    ],
    previousStatement: null,
    nextStatement: null,
    colour: 200,
    tooltip: "Write a value to the Studio output panel",
  },
  {
    type: "studio_message_text",
    message0: "message text",
    output: "String",
    colour: 270,
    tooltip: "The text of the message currently being handled",
  },
];
Blockly.common.defineBlocksWithJsonArray(blockDefinitions);

function quote(value: unknown): string {
  return JSON.stringify(String(value ?? ""));
}

function registerGenerator(type: string, generator: (block: any) => string | [string, number]): void {
  if (jsGenerator.forBlock) {
    jsGenerator.forBlock[type] = generator;
  }
  jsGenerator[type] = generator;
}

registerGenerator("studio_publish", (block) => {
  const namespace = quote(block.getFieldValue("NAMESPACE"));
  const track = quote(block.getFieldValue("TRACK"));
  const text = quote(block.getFieldValue("TEXT"));
  return `moq.publish(${namespace}, ${track}, ${text});\n`;
});

registerGenerator("studio_subscribe", (block) => {
  const namespace = quote(block.getFieldValue("NAMESPACE"));
  const track = quote(block.getFieldValue("TRACK"));
  return `moq.subscribe(${namespace}, ${track});\n`;
});

registerGenerator("studio_on_message", (block) => {
  const namespace = quote(block.getFieldValue("NAMESPACE"));
  const track = quote(block.getFieldValue("TRACK"));
  const childCode = jsGenerator.statementToCode(block, "DO");
  return `moq.onMessage(${namespace}, ${track}, (message) => {\n` +
    "  lastMessage = message;\n" + childCode + "});\n";
});

registerGenerator("studio_say", (block) => {
  const value = jsGenerator.valueToCode(block, "VALUE", ORDER_NONE) || "''";
  return `say(${value});\n`;
});

registerGenerator("studio_message_text", () => {
  return ["lastMessage", ORDER_ATOMIC];
});

const toolbox = {
  kind: "categoryToolbox",
  contents: [
    {
      kind: "category",
      name: "MOQ",
      colour: "270",
      contents: [
        { kind: "block", type: "studio_publish" },
        { kind: "block", type: "studio_subscribe" },
        { kind: "block", type: "studio_on_message" },
        { kind: "block", type: "studio_message_text" },
      ],
    },
    {
      kind: "category",
      name: "Output",
      colour: "200",
      contents: [
        {
          kind: "block",
          type: "studio_say",
          inputs: {
            VALUE: {
              shadow: {
                type: "text",
                fields: { TEXT: "hello" },
              },
            },
          },
        },
      ],
    },
    {
      kind: "category",
      name: "Logic",
      colour: "210",
      contents: [
        { kind: "block", type: "logic_boolean" },
        { kind: "block", type: "logic_compare" },
        { kind: "block", type: "logic_operation" },
        { kind: "block", type: "logic_negate" },
        { kind: "block", type: "controls_if" },
      ],
    },
    {
      kind: "category",
      name: "Loops",
      colour: "120",
      contents: [
        { kind: "block", type: "controls_repeat_ext" },
        { kind: "block", type: "controls_whileUntil" },
      ],
    },
    {
      kind: "category",
      name: "Math",
      colour: "230",
      contents: [
        { kind: "block", type: "math_number" },
        { kind: "block", type: "math_arithmetic" },
      ],
    },
    {
      kind: "category",
      name: "Text",
      colour: "160",
      contents: [
        { kind: "block", type: "text" },
        { kind: "block", type: "text_join" },
      ],
    },
    { kind: "category", name: "Variables", colour: "330", custom: "VARIABLE" },
    { kind: "category", name: "Functions", colour: "290", custom: "PROCEDURE" },
  ],
};

const workspace = Blockly.inject("blocklyDiv", {
  toolbox,
  grid: { spacing: 20, length: 3, colour: "#dbeafe", snap: true },
  zoom: { controls: true, wheel: true, startScale: 0.85 },
  trashcan: true,
  move: { scrollbars: true, drag: true, wheel: true },
});

function newBlock(type: string, fields?: Record<string, string>): any {
  const block = workspace.newBlock(type);
  block.initSvg();
  block.render();
  if (fields) {
    for (const [name, value] of Object.entries(fields)) {
      block.setFieldValue(value, name);
    }
  }
  return block;
}

function attachText(block: any, inputName: string, text: string): void {
  const textBlock = newBlock("text", { TEXT: text });
  block.getInput(inputName).connection.connect(textBlock.outputConnection);
}

function createInitialWorkspace(): void {
  const subscribe = newBlock("studio_subscribe", {
    NAMESPACE: "moqumoqu",
    TRACK: "vpl",
  });
  const sayHello = newBlock("studio_say");
  const publish = newBlock("studio_publish", {
    NAMESPACE: "moqumoqu",
    TRACK: "vpl",
    TEXT: "Hello MOQ from Studio",
  });
  attachText(sayHello, "VALUE", "Hello MOQ from Studio");
  subscribe.nextConnection.connect(sayHello.previousConnection);
  sayHello.nextConnection.connect(publish.previousConnection);
  subscribe.moveBy(40, 40);

  const onMessage = newBlock("studio_on_message", {
    NAMESPACE: "moqumoqu",
    TRACK: "vpl",
  });
  const sayMessage = newBlock("studio_say");
  const messageText = newBlock("studio_message_text");
  sayMessage.getInput("VALUE").connection.connect(messageText.outputConnection);
  onMessage.getInput("DO").connection.connect(sayMessage.previousConnection);
  onMessage.moveBy(40, 380);
}

let loading = true;
let saveTimer: number | undefined;
let currentCode = "";

function generateCode(): string {
  const generated = jsGenerator.workspaceToCode(workspace) || "";
  return "// Generated by Moqumoqu Studio\n" + generated;
}

function updateCodePreview(): void {
  try {
    currentCode = generateCode();
    codeElement.textContent = currentCode;
  } catch (error) {
    currentCode = "";
    codeElement.textContent = "// Code generation error: " + String(error);
  }
}

function saveLocal(): void {
  try {
    const state = Blockly.serialization.workspaces.save(workspace);
    localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch (error) {
    console.warn("Failed to save project locally:", error);
  }
}

function scheduleSave(): void {
  if (loading) {
    return;
  }
  if (saveTimer !== undefined) {
    clearTimeout(saveTimer);
  }
  saveTimer = window.setTimeout(saveLocal, 300);
}

function updateFromWorkspace(): void {
  updateCodePreview();
  scheduleSave();
}

function loadStoredProject(): boolean {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      return false;
    }
    const state = JSON.parse(raw);
    Blockly.serialization.workspaces.load(state, workspace);
    return true;
  } catch (error) {
    console.warn("Failed to load stored project:", error);
    return false;
  }
}

function resetWorkspace(): void {
  loading = true;
  workspace.clear();
  createInitialWorkspace();
  loading = false;
  updateCodePreview();
  saveLocal();
}

workspace.addChangeListener((event: any) => {
  if (event && event.isUiEvent) {
    return;
  }
  updateFromWorkspace();
});

if (!loadStoredProject()) {
  createInitialWorkspace();
}
loading = false;
updateCodePreview();

function appendOutput(text: string, isError: boolean = false): void {
  const line = document.createElement("div");
  line.className = isError ? "line error" : "line";
  line.textContent = text;
  outputElement.appendChild(line);
  while (outputElement.children.length > 200) {
    outputElement.removeChild(outputElement.firstChild as Node);
  }
  outputElement.scrollTop = outputElement.scrollHeight;
}

function setRuntimeStatus(text: string): void {
  runtimeStatus.textContent = text;
}

let runtimeFrame: HTMLIFrameElement | null = null;

function stopRuntime(appendMessage?: string): void {
  if (runtimeFrame) {
    runtimeFrame.remove();
    runtimeFrame = null;
  }
  runButton.disabled = false;
  stopButton.disabled = true;
  setRuntimeStatus("stopped");
  if (appendMessage) {
    appendOutput(appendMessage);
  }
}

function runApp(): void {
  stopRuntime();
  updateCodePreview();
  if (!currentCode) {
    appendOutput("Code generation failed; see the Generated JavaScript panel.", true);
    return;
  }
  outputElement.replaceChildren();
  const iframe = document.createElement("iframe");
  iframe.src = "runtime.html";
  iframe.setAttribute("sandbox", "allow-scripts");
  iframe.style.display = "none";
  runtimeFrame = iframe;
  runButton.disabled = true;
  stopButton.disabled = false;
  setRuntimeStatus("starting");
  iframe.addEventListener("load", () => {
    if (runtimeFrame !== iframe || !iframe.contentWindow) {
      return;
    }
    iframe.contentWindow.postMessage(
      { type: "run", bridgeUrl: BRIDGE_URL, code: currentCode },
      "*"
    );
  });
  runtimeHost.appendChild(iframe);
}

window.addEventListener("message", (event: MessageEvent) => {
  if (!runtimeFrame || event.source !== runtimeFrame.contentWindow) {
    return;
  }
  const data = event.data as RunOutputMessage | null;
  if (!data || typeof data !== "object") {
    return;
  }
  if (data.type === "output") {
    appendOutput(String(data.text ?? ""));
  } else if (data.type === "error") {
    appendOutput("Error: " + String(data.text ?? "unknown error"), true);
  } else if (data.type === "status") {
    setRuntimeStatus(String(data.text ?? ""));
  }
});

runButton.addEventListener("click", runApp);
stopButton.addEventListener("click", () => stopRuntime("Stopped."));

newButton.addEventListener("click", () => {
  if (window.confirm("Reset the current project?")) {
    resetWorkspace();
  }
});

saveButton.addEventListener("click", () => {
  const state = Blockly.serialization.workspaces.save(workspace);
  const blob = new Blob([JSON.stringify(state, null, 2) + "\n"], {
    type: "application/json",
  });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = "moqumoqu-studio-project.json";
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  URL.revokeObjectURL(url);
});

loadButton.addEventListener("click", () => {
  loadFileInput.click();
});

loadFileInput.addEventListener("change", async () => {
  const file = loadFileInput.files?.[0];
  loadFileInput.value = "";
  if (!file) {
    return;
  }
  try {
    const state = JSON.parse(await file.text());
    Blockly.serialization.workspaces.load(state, workspace);
    updateCodePreview();
    saveLocal();
  } catch (error) {
    appendOutput("Failed to load project: " + String(error), true);
  }
});
