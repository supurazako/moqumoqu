declare const Blockly: any;

interface StudioComponent {
  id: string;
  type: "label" | "button" | "input";
  text: string;
  icon?: string;
}

interface StudioProject {
  version: 2;
  workspace: unknown;
  components: StudioComponent[];
}

type TemplateId = "hello" | "chat" | "two-buttons" | "echo";

interface RunOutputMessage {
  type?: string;
  text?: unknown;
  state?: unknown;
}

type AppState = "idle" | "starting" | "running" | "error";
type BridgeState = "none" | "connecting" | "connected" | "offline" | "error";

interface StatusChipInfo {
  label: string;
  icon: string;
  tone: "muted" | "warn" | "ok" | "error";
  spin?: boolean;
}

const APP_STATUS: Record<AppState, StatusChipInfo> = {
  idle: { label: "App: Ready", icon: "circle-check", tone: "muted" },
  starting: { label: "App: Starting", icon: "loader-2", tone: "warn", spin: true },
  running: { label: "App: Running", icon: "player-play", tone: "ok" },
  error: { label: "App: Error", icon: "alert-triangle", tone: "error" },
};

const BRIDGE_STATUS: Record<BridgeState, StatusChipInfo> = {
  none: { label: "Bridge: —", icon: "minus", tone: "muted" },
  connecting: { label: "Bridge: Connecting", icon: "loader-2", tone: "warn", spin: true },
  connected: { label: "Bridge: Connected", icon: "plug-connected", tone: "ok" },
  offline: { label: "Bridge: Offline", icon: "plug-off", tone: "error" },
  error: { label: "Bridge: Error", icon: "plug-off", tone: "error" },
};

const STORAGE_KEY = "moqumoqu-studio-project-v2";
const ORDER_ATOMIC = 0;
const ORDER_NONE = 99;
const DEFAULT_NAMESPACE = "moqumoqu";
const DEFAULT_TRACK = "vpl";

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
const stageHost = byId<HTMLDivElement>("stageHost");
const stagePanel = byId<HTMLElement>("stagePanel");
const expandStageButton = byId<HTMLButtonElement>("expandStage");
const appStatus = byId<HTMLSpanElement>("appStatus");
const appStatusIcon = byId<HTMLSpanElement>("appStatusIcon");
const appStatusText = byId<HTMLSpanElement>("appStatusText");
const bridgeStatus = byId<HTMLSpanElement>("bridgeStatus");
const bridgeStatusIcon = byId<HTMLSpanElement>("bridgeStatusIcon");
const bridgeStatusText = byId<HTMLSpanElement>("bridgeStatusText");
const stageBanner = byId<HTMLDivElement>("stageBanner");
const stageBannerIcon = byId<HTMLSpanElement>("stageBannerIcon");
const stageBannerText = byId<HTMLSpanElement>("stageBannerText");
const stageBannerRun = byId<HTMLButtonElement>("stageBannerRun");
const componentList = byId<HTMLDivElement>("componentList");
const addLabelButton = byId<HTMLButtonElement>("addLabel");
const addButtonButton = byId<HTMLButtonElement>("addButton");
const addInputButton = byId<HTMLButtonElement>("addInput");
const templateSelect = byId<HTMLSelectElement>("templateSelect");
const outputElement = byId<HTMLDivElement>("output");
const clearOutputButton = byId<HTMLButtonElement>("clearOutput");
const pauseOutputButton = byId<HTMLButtonElement>("pauseOutput");
const pausedCount = byId<HTMLSpanElement>("pausedCount");
const codeElement = byId<HTMLPreElement>("code");
const runButton = byId<HTMLButtonElement>("run");
const stopButton = byId<HTMLButtonElement>("stop");
const newButton = byId<HTMLButtonElement>("newProject");
const saveButton = byId<HTMLButtonElement>("saveProject");
const loadButton = byId<HTMLButtonElement>("loadProject");
const loadFileInput = byId<HTMLInputElement>("loadFile");
const tabs = Array.from(document.querySelectorAll<HTMLButtonElement>(".tab"));
const tabPanels = Array.from(document.querySelectorAll<HTMLElement>(".tab-panel"));

bridgeTarget.textContent = displayBridgeUrl(BRIDGE_URL);
bridgeTarget.title = displayBridgeUrl(BRIDGE_URL);
decorateUiIcons();

if (typeof Blockly === "undefined") {
  outputElement.textContent = "Blockly failed to load.";
  throw new Error("Blockly failed to load");
}

const jsGenerator = Blockly.JavaScript?.javascriptGenerator || Blockly.JavaScript;
if (!jsGenerator) {
  outputElement.textContent = "Blockly JavaScript generator failed to load.";
  throw new Error("Blockly JavaScript generator failed to load");
}

let components: StudioComponent[] = [];
let loading = true;
let saveTimer: number | undefined;
let currentCode = "";
let outputPaused = false;
let pausedLines: Array<{ text: string; isError: boolean }> = [];
let isRunning = false;
let stageFrame: HTMLIFrameElement | null = null;
let activeRunCode: string | null = null;
let stageExpanded = false;

function setStageExpanded(expanded: boolean): void {
  stageExpanded = expanded;
  stagePanel.classList.toggle("expanded", expanded);
  setButtonContent(
    expandStageButton,
    expanded ? "Close" : "Full screen",
    expanded ? "minimize" : "maximize"
  );
  expandStageButton.setAttribute(
    "aria-label",
    expanded ? "Close full screen stage" : "Full screen stage"
  );
}

function cloneComponents(list: StudioComponent[]): StudioComponent[] {
  return list.map((component) => ({ ...component }));
}

function helloComponents(): StudioComponent[] {
  return [
    { id: "label1", type: "label", text: "Hello MOQ from Studio" },
    { id: "button1", type: "button", text: "Send hello", icon: "send" },
  ];
}

function twoButtonComponents(): StudioComponent[] {
  return [
    { id: "label1", type: "label", text: "Last message" },
    { id: "button1", type: "button", text: "Hello", icon: "heart" },
    { id: "button2", type: "button", text: "Bye", icon: "flag" },
  ];
}

function chatComponents(): StudioComponent[] {
  return [
    { id: "label1", type: "label", text: "Waiting for messages" },
    { id: "input1", type: "input", text: "" },
    { id: "button1", type: "button", text: "Send", icon: "send" },
  ];
}

function echoComponents(): StudioComponent[] {
  return [
    { id: "label1", type: "label", text: "Waiting for message" },
    { id: "button1", type: "button", text: "Send ping", icon: "broadcast" },
  ];
}

function componentOptions(type?: "label" | "button"): [string, string][] {
  const matching = type
    ? components.filter((component) => component.type === type)
    : components;
  if (matching.length === 0) {
    return [["(no component)", ""]];
  }
  return matching.map((component) => [component.id, component.id]);
}

const blockDefinitions = [
  {
    type: "studio_publish",
    message0: "publish namespace %1 track %2 text %3",
    args0: [
      { type: "field_input", name: "NAMESPACE", text: DEFAULT_NAMESPACE },
      { type: "field_input", name: "TRACK", text: DEFAULT_TRACK },
      { type: "field_input", name: "TEXT", text: "Hello MOQ from Studio" },
    ],
    previousStatement: null,
    nextStatement: null,
    colour: 270,
    tooltip: "Publish a text Object to a MOQT track",
  },
  {
    type: "studio_publish_value",
    message0: "publish namespace %1 track %2 message %3",
    args0: [
      { type: "field_input", name: "NAMESPACE", text: DEFAULT_NAMESPACE },
      { type: "field_input", name: "TRACK", text: DEFAULT_TRACK },
      { type: "input_value", name: "TEXT", check: "String" },
    ],
    previousStatement: null,
    nextStatement: null,
    colour: 270,
    tooltip: "Publish a computed text Object to a MOQT track",
  },
  {
    type: "studio_subscribe",
    message0: "subscribe namespace %1 track %2",
    args0: [
      { type: "field_input", name: "NAMESPACE", text: DEFAULT_NAMESPACE },
      { type: "field_input", name: "TRACK", text: DEFAULT_TRACK },
    ],
    previousStatement: null,
    nextStatement: null,
    colour: 270,
    tooltip: "Subscribe to a MOQT track",
  },
  {
    type: "studio_on_message",
    message0: "when message arrives on namespace %1 track %2",
    args0: [
      { type: "field_input", name: "NAMESPACE", text: DEFAULT_NAMESPACE },
      { type: "field_input", name: "TRACK", text: DEFAULT_TRACK },
    ],
    message1: "%1",
    args1: [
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

Blockly.Blocks["studio_set_text"] = {
  init(this: any): void {
    this.appendDummyInput()
      .appendField("set")
      .appendField(new Blockly.FieldDropdown(() => componentOptions()), "COMPONENT")
      .appendField("text to");
    this.appendValueInput("VALUE").setCheck("String");
    this.setPreviousStatement(true, null);
    this.setNextStatement(true, null);
    this.setColour(270);
    this.setTooltip("Set the text of a label or button");
  },
};

Blockly.Blocks["studio_on_click"] = {
  init(this: any): void {
    this.appendDummyInput()
      .appendField("when")
      .appendField(new Blockly.FieldDropdown(() => componentOptions("button")), "COMPONENT")
      .appendField("clicked");
    this.appendStatementInput("DO");
    this.setColour(270);
    this.setTooltip("Run these blocks when the button is clicked");
  },
};

Blockly.Blocks["studio_get_text"] = {
  init(this: any): void {
    this.appendDummyInput()
      .appendField(new Blockly.FieldDropdown(() => componentOptions()), "COMPONENT")
      .appendField("text");
    this.setOutput(true, "String");
    this.setColour(270);
    this.setTooltip("Get the current text of a label or button");
  },
};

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

registerGenerator("studio_publish_value", (block) => {
  const namespace = quote(block.getFieldValue("NAMESPACE"));
  const track = quote(block.getFieldValue("TRACK"));
  const value = jsGenerator.valueToCode(block, "TEXT", ORDER_NONE) || "''";
  return `moq.publish(${namespace}, ${track}, String(${value}));\n`;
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

registerGenerator("studio_set_text", (block) => {
  const component = quote(block.getFieldValue("COMPONENT"));
  const value = jsGenerator.valueToCode(block, "VALUE", ORDER_NONE) || "''";
  return `ui.setText(${component}, ${value});\n`;
});

registerGenerator("studio_on_click", (block) => {
  const component = quote(block.getFieldValue("COMPONENT"));
  const childCode = jsGenerator.statementToCode(block, "DO");
  return `ui.onClick(${component}, () => {\n${childCode}});\n`;
});

registerGenerator("studio_get_text", (block) => {
  const component = quote(block.getFieldValue("COMPONENT"));
  return [`ui.getText(${component})`, ORDER_ATOMIC];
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
        {
          kind: "block",
          type: "studio_publish_value",
          inputs: {
            TEXT: {
              shadow: {
                type: "text",
                fields: { TEXT: "hello" },
              },
            },
          },
        },
        { kind: "block", type: "studio_subscribe" },
        { kind: "block", type: "studio_on_message" },
        { kind: "block", type: "studio_message_text" },
      ],
    },
    {
      kind: "category",
      name: "UI",
      colour: "290",
      contents: [
        { kind: "block", type: "studio_set_text" },
        { kind: "block", type: "studio_on_click" },
        { kind: "block", type: "studio_get_text" },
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

function makeSayText(text: string): any {
  const say = newBlock("studio_say");
  const textBlock = newBlock("text", { TEXT: text });
  say.getInput("VALUE").connection.connect(textBlock.outputConnection);
  return say;
}

function makeSetText(componentId: string, value: any): any {
  const block = newBlock("studio_set_text");
  block.setFieldValue(componentId, "COMPONENT");
  block.getInput("VALUE").connection.connect(value.outputConnection);
  return block;
}

function attachDo(parent: any, first: any): void {
  parent.getInput("DO").connection.connect(first.previousConnection);
}

function applyTemplate(templateId: TemplateId, persist: boolean = true): void {
  if (isRunning) {
    stopRuntime();
  }
  loading = true;
  Blockly.Events.disable();
  try {
    workspace.clear();
    if (templateId === "two-buttons") {
      components = cloneComponents(twoButtonComponents());
    } else if (templateId === "chat") {
      components = cloneComponents(chatComponents());
    } else if (templateId === "echo") {
      components = cloneComponents(echoComponents());
    } else {
      components = cloneComponents(helloComponents());
    }

    const subscribe = newBlock("studio_subscribe", {
      NAMESPACE: DEFAULT_NAMESPACE,
      TRACK: DEFAULT_TRACK,
    });
    subscribe.moveBy(40, 30);

    const onMessage = newBlock("studio_on_message", {
      NAMESPACE: DEFAULT_NAMESPACE,
      TRACK: DEFAULT_TRACK,
    });
    if (templateId === "echo") {
      const sayMessage = newBlock("studio_say");
      const messageForSay = newBlock("studio_message_text");
      sayMessage.getInput("VALUE").connection.connect(messageForSay.outputConnection);
      const setLabel = makeSetText("label1", newBlock("studio_message_text"));
      sayMessage.nextConnection.connect(setLabel.previousConnection);
      attachDo(onMessage, sayMessage);
    } else {
      const setLabel = makeSetText("label1", newBlock("studio_message_text"));
      attachDo(onMessage, setLabel);
    }
    onMessage.moveBy(20, 160);

    if (templateId === "two-buttons") {
      const onClickOne = newBlock("studio_on_click");
      onClickOne.setFieldValue("button1", "COMPONENT");
      attachDo(
        onClickOne,
        newBlock("studio_publish", {
          NAMESPACE: DEFAULT_NAMESPACE,
          TRACK: DEFAULT_TRACK,
          TEXT: "Hello",
        })
      );
      onClickOne.moveBy(20, 340);

      const onClickTwo = newBlock("studio_on_click");
      onClickTwo.setFieldValue("button2", "COMPONENT");
      attachDo(
        onClickTwo,
        newBlock("studio_publish", {
          NAMESPACE: DEFAULT_NAMESPACE,
          TRACK: DEFAULT_TRACK,
          TEXT: "Bye",
        })
      );
      onClickTwo.moveBy(20, 470);
    } else if (templateId === "chat") {
      const onClick = newBlock("studio_on_click");
      onClick.setFieldValue("button1", "COMPONENT");
      const publishValue = newBlock("studio_publish_value", {
        NAMESPACE: DEFAULT_NAMESPACE,
        TRACK: DEFAULT_TRACK,
      });
      const getInputText = newBlock("studio_get_text");
      getInputText.setFieldValue("input1", "COMPONENT");
      publishValue.getInput("TEXT").connection.connect(getInputText.outputConnection);
      const clearInput = makeSetText("input1", newBlock("text", { TEXT: "" }));
      publishValue.nextConnection.connect(clearInput.previousConnection);
      attachDo(onClick, publishValue);
      onClick.moveBy(20, 340);
    } else {
      const onClick = newBlock("studio_on_click");
      onClick.setFieldValue("button1", "COMPONENT");
      const message = templateId === "echo" ? "ping" : "Hello MOQ from Studio";
      attachDo(
        onClick,
        newBlock("studio_publish", {
          NAMESPACE: DEFAULT_NAMESPACE,
          TRACK: DEFAULT_TRACK,
          TEXT: message,
        })
      );
      onClick.moveBy(20, 340);
    }
  } finally {
    Blockly.Events.enable();
  }
  loading = false;
  renderComponentList();
  updateCodePreview();
  sendStagePreview();
  if (persist) {
    saveLocal();
  }
}

function makeIconSelect(component: StudioComponent, preview: HTMLElement): HTMLSelectElement {
  const select = document.createElement("select");
  select.className = "icon-select";
  select.setAttribute("aria-label", "Icon for " + component.id);

  const none = document.createElement("option");
  none.value = "";
  none.textContent = "No icon";
  select.appendChild(none);

  const all = iconIds();
  const custom = all.filter((id) => id.startsWith("moq-"));
  const tabler = all.filter((id) => !id.startsWith("moq-"));
  const addGroup = (label: string, ids: string[]): void => {
    if (ids.length === 0) {
      return;
    }
    const group = document.createElement("optgroup");
    group.label = label;
    for (const id of ids) {
      const option = document.createElement("option");
      option.value = id;
      option.textContent = iconDisplayName(id);
      group.appendChild(option);
    }
    select.appendChild(group);
  };
  addGroup("MOQ", custom);
  addGroup("Tabler", tabler);

  select.value = component.icon && all.includes(component.icon) ? component.icon : "";
  select.addEventListener("change", () => {
    if (select.value) {
      component.icon = select.value;
    } else {
      delete component.icon;
    }
    preview.innerHTML = component.icon ? iconMarkup(component.icon) : "";
    scheduleSave();
    sendStagePreview();
  });
  return select;
}

function renderComponentList(): void {
  componentList.replaceChildren();
  if (components.length === 0) {
    const empty = document.createElement("div");
    empty.className = "component-empty";
    empty.textContent = "No components yet.";
    componentList.appendChild(empty);
    return;
  }
  for (const component of components) {
    const row = document.createElement("div");
    row.className = "component-row";

    const id = document.createElement("span");
    id.className = component.type === "button"
      ? "component-id button"
      : component.type === "input"
        ? "component-id input"
        : "component-id";
    id.textContent = component.id;
    id.title = component.type;

    const fields = document.createElement("div");
    fields.className = "component-fields";

    const input = document.createElement("input");
    input.type = "text";
    input.value = component.text;
    if (component.type === "input") {
      input.placeholder = "Initial text";
    }
    input.setAttribute("aria-label", "Text for " + component.id);
    input.addEventListener("input", () => {
      component.text = input.value;
      scheduleSave();
      sendStagePreview();
    });
    fields.appendChild(input);

    if (component.type === "button") {
      const styleRow = document.createElement("div");
      styleRow.className = "button-style-row";
      const preview = document.createElement("span");
      preview.className = "icon-preview";
      preview.innerHTML = component.icon ? iconMarkup(component.icon) : "";
      const select = makeIconSelect(component, preview);
      styleRow.append(select, preview);
      fields.appendChild(styleRow);
    }

    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "icon-button";
    remove.innerHTML = iconMarkup("trash") || "×";
    remove.title = "Remove " + component.id;
    remove.setAttribute("aria-label", "Remove " + component.id);
    remove.addEventListener("click", () => removeComponent(component.id));

    row.append(id, fields, remove);
    componentList.appendChild(row);
  }
}

function nextComponentId(type: "label" | "button" | "input"): string {
  let index = 1;
  while (components.some((component) => component.id === type + index)) {
    index += 1;
  }
  return type + index;
}

function addComponent(type: "label" | "button" | "input"): void {
  const id = nextComponentId(type);
  const component: StudioComponent = {
    id,
    type,
    text: type === "label" ? "New label" : type === "button" ? "Button" : "",
  };
  if (type === "button") {
    component.icon = "plus";
  }
  components.push(component);
  renderComponentList();
  scheduleSave();
  sendStagePreview();
}

function removeComponent(id: string): void {
  components = components.filter((component) => component.id !== id);
  renderComponentList();
  scheduleSave();
  sendStagePreview();
}

function serializeProject(): StudioProject {
  return {
    version: 2,
    workspace: Blockly.serialization.workspaces.save(workspace),
    components: cloneComponents(components),
  };
}

interface StudioWindow extends Window {
  MOQUMOQU_ICONS?: Record<string, string>;
}

function iconIds(): string[] {
  const icons = (window as StudioWindow).MOQUMOQU_ICONS || {};
  return Object.keys(icons);
}

function iconDisplayName(id: string): string {
  return id.startsWith("moq-") ? id.slice("moq-".length) : id;
}

function iconMarkup(id: string): string {
  const icons = (window as StudioWindow).MOQUMOQU_ICONS || {};
  const inner = icons[id];
  if (!inner) {
    return "";
  }
  return '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false">' +
    inner + "</svg>";
}

function createUiIcon(iconId: string): HTMLSpanElement | null {
  const markup = iconMarkup(iconId);
  if (!markup) {
    return null;
  }
  const span = document.createElement("span");
  span.className = "ui-icon";
  span.setAttribute("aria-hidden", "true");
  span.innerHTML = markup;
  return span;
}

function applyButtonContent(button: HTMLButtonElement, label: string, iconId: string): void {
  button.replaceChildren();
  const icon = createUiIcon(iconId);
  if (icon) {
    button.appendChild(icon);
  }
  const text = document.createElement("span");
  text.textContent = label;
  button.appendChild(text);
  button.dataset.label = label;
  button.dataset.uiIcon = iconId;
}

function setButtonContent(button: HTMLButtonElement, label: string, iconId: string): void {
  applyButtonContent(button, label, iconId);
}

function decorateUiIcons(): void {
  for (const button of Array.from(document.querySelectorAll<HTMLButtonElement>("button[data-ui-icon]"))) {
    const iconId = button.dataset.uiIcon || "";
    const label = button.dataset.label || (button.textContent || "").trim();
    applyButtonContent(button, label, iconId);
  }
  for (const slot of Array.from(document.querySelectorAll<HTMLElement>("[data-icon-slot]"))) {
    const markup = iconMarkup(slot.dataset.iconSlot || "");
    if (markup) {
      slot.innerHTML = markup;
      slot.setAttribute("aria-hidden", "true");
    }
  }
}

function normalizeComponents(value: unknown): StudioComponent[] {
  if (!Array.isArray(value)) {
    return cloneComponents(helloComponents());
  }
  const knownIcons = new Set(iconIds());
  const result: StudioComponent[] = [];
  for (const item of value) {
    if (!item || typeof item !== "object") {
      continue;
    }
    const raw = item as { id?: unknown; type?: unknown; text?: unknown; icon?: unknown };
    const type = raw.type === "button"
      ? "button"
      : raw.type === "label"
        ? "label"
        : raw.type === "input"
          ? "input"
          : null;
    const id = String(raw.id ?? "").trim();
    if (!type || !id) {
      continue;
    }
    const icon = typeof raw.icon === "string" && knownIcons.has(raw.icon)
      ? raw.icon
      : undefined;
    const component: StudioComponent = { id, type, text: String(raw.text ?? "") };
    if (type === "button" && icon) {
      component.icon = icon;
    }
    result.push(component);
  }
  return result;
}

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
    localStorage.setItem(STORAGE_KEY, JSON.stringify(serializeProject()));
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

function loadProjectFromObject(parsed: any): boolean {
  if (!parsed || typeof parsed !== "object") {
    return false;
  }
  const legacyWorkspace = !parsed.version && parsed.blocks;
  if (parsed.version === 2 && parsed.workspace) {
    loading = true;
    Blockly.Events.disable();
    try {
      components = normalizeComponents(parsed.components);
      workspace.clear();
      Blockly.serialization.workspaces.load(parsed.workspace, workspace);
    } finally {
      Blockly.Events.enable();
    }
    loading = false;
    renderComponentList();
    updateCodePreview();
    sendStagePreview();
    return true;
  }
  if (legacyWorkspace) {
    loading = true;
    Blockly.Events.disable();
    try {
      components = cloneComponents(helloComponents());
      workspace.clear();
      Blockly.serialization.workspaces.load(parsed, workspace);
    } finally {
      Blockly.Events.enable();
    }
    loading = false;
    renderComponentList();
    updateCodePreview();
    sendStagePreview();
    return true;
  }
  return false;
}

function loadStoredProject(): boolean {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      return false;
    }
    return loadProjectFromObject(JSON.parse(raw));
  } catch (error) {
    console.warn("Failed to load stored project:", error);
    return false;
  }
}

workspace.addChangeListener((event: any) => {
  if (event && event.isUiEvent) {
    return;
  }
  updateFromWorkspace();
});

if (!loadStoredProject()) {
  applyTemplate("hello", false);
}

function selectTab(name: string): void {
  for (const tab of tabs) {
    const active = tab.dataset.tab === name;
    tab.classList.toggle("active", active);
    tab.setAttribute("aria-selected", String(active));
  }
  for (const panel of tabPanels) {
    panel.classList.toggle("active", panel.dataset.tabPanel === name);
  }
}

for (const tab of tabs) {
  tab.addEventListener("click", () => {
    selectTab(tab.dataset.tab || "components");
  });
}

function updatePausedCount(): void {
  pausedCount.textContent = pausedLines.length > 0
    ? "(" + pausedLines.length + " paused)"
    : "";
}

function appendOutputLine(text: string, isError: boolean = false): void {
  const line = document.createElement("div");
  line.className = isError ? "line error" : "line";
  line.textContent = text;
  outputElement.appendChild(line);
  while (outputElement.children.length > 200) {
    outputElement.removeChild(outputElement.firstChild as Node);
  }
  outputElement.scrollTop = outputElement.scrollHeight;
}

function appendOutput(text: string, isError: boolean = false): void {
  if (outputPaused) {
    pausedLines.push({ text, isError });
    while (pausedLines.length > 200) {
      pausedLines.shift();
    }
    updatePausedCount();
    return;
  }
  appendOutputLine(text, isError);
}

function setAppState(state: AppState): void {
  const info = APP_STATUS[state];
  appStatus.dataset.tone = info.tone;
  appStatus.classList.toggle("spin", Boolean(info.spin));
  appStatusIcon.innerHTML = iconMarkup(info.icon);
  appStatusText.textContent = info.label;
}

function setBridgeState(state: BridgeState): void {
  const info = BRIDGE_STATUS[state];
  bridgeStatus.dataset.tone = info.tone;
  bridgeStatus.classList.toggle("spin", Boolean(info.spin));
  bridgeStatusIcon.innerHTML = iconMarkup(info.icon);
  bridgeStatusText.textContent = info.label;
}

function showStageBanner(message: string): void {
  stageBannerText.textContent = message;
  stageBannerIcon.innerHTML = iconMarkup("alert-triangle");
  stageBanner.hidden = false;
}

function hideStageBanner(): void {
  stageBanner.hidden = true;
  stageBannerText.textContent = "";
}

function postToStage(message: unknown): void {
  if (!stageFrame || !stageFrame.contentWindow) {
    return;
  }
  stageFrame.contentWindow.postMessage(message, "*");
}

function sendStagePreview(): void {
  if (!isRunning) {
    postToStage({
      type: "preview",
      components: cloneComponents(components),
    });
  }
}

function mountStage(runCode: string | null): void {
  activeRunCode = runCode;
  if (stageFrame) {
    stageFrame.remove();
    stageFrame = null;
  }
  const iframe = document.createElement("iframe");
  iframe.className = "stage-frame";
  iframe.src = "runtime.html";
  iframe.setAttribute("sandbox", "allow-scripts");
  iframe.title = "App preview";
  stageFrame = iframe;
  iframe.addEventListener("load", () => {
    if (stageFrame !== iframe || !iframe.contentWindow) {
      return;
    }
    if (activeRunCode !== null) {
      iframe.contentWindow.postMessage(
        {
          type: "run",
          bridgeUrl: BRIDGE_URL,
          code: activeRunCode,
          components: cloneComponents(components),
        },
        "*"
      );
    } else {
      iframe.contentWindow.postMessage(
        { type: "preview", components: cloneComponents(components) },
        "*"
      );
    }
  });
  stageHost.replaceChildren(iframe);
}

function stopRuntime(appendMessage?: string): void {
  isRunning = false;
  activeRunCode = null;
  mountStage(null);
  runButton.disabled = false;
  stopButton.disabled = true;
  setAppState("idle");
  setBridgeState("none");
  hideStageBanner();
  if (appendMessage) {
    appendOutput(appendMessage);
  }
}

function runApp(): void {
  updateCodePreview();
  if (!currentCode) {
    selectTab("output");
    appendOutput("Code generation failed; see the Code tab.", true);
    setAppState("error");
    setBridgeState("none");
    showStageBanner("Code generation failed. Check the Code tab.");
    return;
  }
  outputElement.replaceChildren();
  pausedLines = [];
  updatePausedCount();
  selectTab("output");
  hideStageBanner();
  isRunning = true;
  runButton.disabled = true;
  stopButton.disabled = false;
  setAppState("starting");
  setBridgeState("connecting");
  mountStage(currentCode);
}

window.addEventListener("message", (event: MessageEvent) => {
  if (!stageFrame || event.source !== stageFrame.contentWindow) {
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
  } else if (data.type === "app_status") {
    if (data.state === "running" || data.state === "error") {
      setAppState(data.state);
    }
  } else if (data.type === "bridge_status") {
    const state = String(data.state ?? "");
    if (state === "connecting" || state === "connected" || state === "offline" || state === "error") {
      setBridgeState(state);
    }
  } else if (data.type === "runtime_error" || data.type === "bridge_error") {
    showStageBanner(String(data.text ?? "Unknown error"));
  } else if (data.type === "stage_escape") {
    setStageExpanded(false);
  }
});

expandStageButton.addEventListener("click", () => {
  setStageExpanded(!stageExpanded);
});

window.addEventListener("keydown", (event: KeyboardEvent) => {
  if (event.key === "Escape" && stageExpanded) {
    setStageExpanded(false);
  }
});

runButton.addEventListener("click", runApp);
stageBannerRun.addEventListener("click", runApp);
stopButton.addEventListener("click", () => stopRuntime("Stopped."));

addLabelButton.addEventListener("click", () => addComponent("label"));
addButtonButton.addEventListener("click", () => addComponent("button"));
addInputButton.addEventListener("click", () => addComponent("input"));

newButton.addEventListener("click", () => {
  if (window.confirm("Reset the current project?")) {
    applyTemplate("hello");
  }
});

templateSelect.addEventListener("change", () => {
  const value = templateSelect.value as TemplateId | "";
  templateSelect.value = "";
  if (!value) {
    return;
  }
  if (!window.confirm("Replace the current project with this template?")) {
    return;
  }
  applyTemplate(value);
});

saveButton.addEventListener("click", () => {
  const blob = new Blob([JSON.stringify(serializeProject(), null, 2) + "\n"], {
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
    if (isRunning) {
      stopRuntime();
    }
    const parsed = JSON.parse(await file.text());
    if (!loadProjectFromObject(parsed)) {
      throw new Error("not a Studio project file");
    }
    saveLocal();
  } catch (error) {
    selectTab("output");
    appendOutput("Failed to load project: " + String(error), true);
  }
});

clearOutputButton.addEventListener("click", () => {
  outputElement.replaceChildren();
  pausedLines = [];
  updatePausedCount();
});

pauseOutputButton.addEventListener("click", () => {
  outputPaused = !outputPaused;
  pauseOutputButton.setAttribute("aria-pressed", String(outputPaused));
  setButtonContent(
    pauseOutputButton,
    outputPaused ? "Resume" : "Pause",
    outputPaused ? "player-play" : "player-pause"
  );
  if (!outputPaused && pausedLines.length > 0) {
    const lines = pausedLines;
    pausedLines = [];
    updatePausedCount();
    for (const line of lines) {
      appendOutputLine(line.text, line.isError);
    }
  } else {
    updatePausedCount();
  }
});

selectTab("components");
setAppState("idle");
setBridgeState("none");
hideStageBanner();
mountStage(null);
