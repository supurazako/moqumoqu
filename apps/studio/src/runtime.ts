(function () {
  "use strict";

  type MessageHandler = (message: string) => void;

  interface SubscriptionHandler {
    namespace: string;
    track: string;
    callback: MessageHandler;
  }

  interface PendingRequest {
    resolve: (value: unknown) => void;
    reject: (error: Error) => void;
    timer: number;
  }

  interface StudioComponent {
    id?: unknown;
    type?: unknown;
    text?: unknown;
    icon?: unknown;
  }

  interface StudioWindow extends Window {
    MOQUMOQU_ICONS?: Record<string, string>;
  }

  interface BridgeMessage {
    type?: string;
    namespace?: unknown;
    track?: unknown;
    text?: unknown;
    error?: unknown;
  }

  interface RunMessage {
    type?: string;
    bridgeUrl?: unknown;
    code?: unknown;
    components?: unknown;
  }

  const stage = document.getElementById("stage") as HTMLDivElement;
  const elements = new Map<string, HTMLElement>();
  const clickHandlers = new Map<string, Array<() => void>>();
  let socket: WebSocket | null = null;
  let pending: PendingRequest | null = null;
  let connectionPromise: Promise<void> = Promise.resolve();
  let commandChain: Promise<void> = Promise.resolve();
  const handlers: SubscriptionHandler[] = [];
  let started = false;

  function post(message: unknown): void {
    window.parent.postMessage(message, "*");
  }

  function errorText(error: unknown): string {
    return error instanceof Error ? error.message : String(error);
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

  function reportError(error: unknown): void {
    post({ type: "error", text: errorText(error) });
  }

  function reportAppError(error: unknown): void {
    const text = errorText(error);
    post({ type: "error", text });
    post({ type: "app_status", state: "error" });
    post({ type: "runtime_error", text });
  }

  function reportBridgeError(text: string, state: "error" | "offline" = "error"): void {
    post({ type: "bridge_status", state });
    post({ type: "bridge_error", text });
    post({ type: "error", text });
  }

  function formatValue(value: unknown): string {
    if (typeof value === "string") {
      return value;
    }
    if (value === undefined) {
      return "undefined";
    }
    if (value === null) {
      return "null";
    }
    if (typeof value === "object") {
      try {
        return JSON.stringify(value);
      } catch {
        return String(value);
      }
    }
    return String(value);
  }

  function say(value: unknown): void {
    post({ type: "output", text: formatValue(value) });
  }

  function labelTextTarget(element: HTMLElement): HTMLElement {
    return (element.querySelector(".app-button-text") as HTMLElement | null) || element;
  }

  function readComponentText(element: HTMLElement): string {
    if (element.dataset.kind === "input") {
      return (element as HTMLInputElement).value;
    }
    return labelTextTarget(element).textContent ?? "";
  }

  function writeComponentText(element: HTMLElement, value: string): void {
    if (element.dataset.kind === "input") {
      (element as HTMLInputElement).value = value;
      return;
    }
    labelTextTarget(element).textContent = value;
  }

  function renderIcon(id: string): HTMLSpanElement | null {
    const icons = (window as StudioWindow).MOQUMOQU_ICONS || {};
    const inner = icons[id];
    if (!inner) {
      return null;
    }
    const span = document.createElement("span");
    span.className = "app-button-icon";
    span.setAttribute("aria-hidden", "true");
    span.innerHTML =
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false">' +
      inner +
      "</svg>";
    return span;
  }

  function renderComponents(components: unknown): void {
    const list = Array.isArray(components) ? (components as StudioComponent[]) : [];
    elements.clear();
    clickHandlers.clear();
    stage.replaceChildren();
    for (const component of list) {
      if (!component || typeof component !== "object") {
        continue;
      }
      const id = String(component.id ?? "");
      if (!id) {
        continue;
      }
      const text = String(component.text ?? "");
      if (component.type === "button") {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "app-button";
        button.dataset.id = id;
        const icon = typeof component.icon === "string" ? renderIcon(component.icon) : null;
        if (icon) {
          button.appendChild(icon);
        }
        const text = document.createElement("span");
        text.className = "app-button-text";
        text.textContent = String(component.text ?? "");
        button.appendChild(text);
        button.addEventListener("click", () => {
          const callbacks = clickHandlers.get(id);
          if (!callbacks) {
            return;
          }
          for (const callback of callbacks) {
            try {
              callback();
            } catch (error) {
              reportAppError(error);
            }
          }
        });
        elements.set(id, button);
        stage.appendChild(button);
      } else if (component.type === "label") {
        const label = document.createElement("div");
        label.className = "app-label";
        label.dataset.id = id;
        label.textContent = text;
        elements.set(id, label);
        stage.appendChild(label);
      } else if (component.type === "input") {
        const input = document.createElement("input");
        input.type = "text";
        input.className = "app-input";
        input.dataset.id = id;
        input.dataset.kind = "input";
        input.value = text;
        input.placeholder = "Type here";
        elements.set(id, input);
        stage.appendChild(input);
      }
    }
    if (elements.size === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-stage";
      empty.textContent = "Add a label or button in the Components tab.";
      stage.appendChild(empty);
    }
  }

  function missingComponent(id: unknown): void {
    reportError(new Error("unknown component: " + String(id ?? "")));
  }

  const ui = {
    setText(id: string, value: unknown): void {
      const element = elements.get(id);
      if (!element) {
        missingComponent(id);
        return;
      }
      writeComponentText(element, formatValue(value));
    },
    getText(id: string): string {
      const element = elements.get(id);
      if (!element) {
        missingComponent(id);
        return "";
      }
      return readComponentText(element);
    },
    onClick(id: string, callback: unknown): void {
      if (typeof callback !== "function") {
        reportError(new Error("onClick needs a function"));
        return;
      }
      if (!elements.has(id)) {
        missingComponent(id);
        return;
      }
      const callbacks = clickHandlers.get(id) ?? [];
      callbacks.push(callback as () => void);
      clickHandlers.set(id, callbacks);
    },
  };

  function handleSocketMessage(text: string): void {
    let data: BridgeMessage;
    try {
      data = JSON.parse(text) as BridgeMessage;
    } catch {
      return;
    }
    if (data.type === "message") {
      const namespace = String(data.namespace ?? "");
      const track = String(data.track ?? "");
      const messageText = String(data.text ?? "");
      for (const handler of handlers) {
        if (handler.namespace === namespace && handler.track === track) {
          try {
            handler.callback(messageText);
          } catch (error) {
            reportAppError(error);
          }
        }
      }
      return;
    }
    if (data.type === "ack" || data.type === "error") {
      if (!pending) {
        if (data.type === "error") {
          reportError(new Error(String(data.error ?? "bridge error")));
        }
        return;
      }
      const current = pending;
      pending = null;
      clearTimeout(current.timer);
      if (data.type === "error") {
        current.reject(new Error(String(data.error ?? "bridge error")));
      } else {
        current.resolve(data);
      }
      return;
    }
    if (data.type === "subscription_closed") {
      reportBridgeError("Subscription closed. Press Run again.", "error");
    }
  }

  function sendRaw(payload: unknown): Promise<unknown> {
    return new Promise((resolve, reject) => {
      if (!socket || socket.readyState !== WebSocket.OPEN) {
        reject(new Error("bridge is not connected"));
        return;
      }
      const timer = window.setTimeout(() => {
        if (pending && pending.reject === reject) {
          pending = null;
        }
        reject(new Error("bridge reply timed out"));
      }, 5000);
      pending = { resolve, reject, timer };
      socket.send(JSON.stringify(payload));
    });
  }

  function enqueue(payload: unknown): Promise<unknown> {
    const task = commandChain.then(async () => {
      await connectionPromise;
      return sendRaw(payload);
    });
    commandChain = task.then(
      () => undefined,
      () => undefined
    );
    task.catch((error: unknown) => reportError(error));
    return task;
  }

  function connect(bridgeUrl: string): Promise<void> {
    post({ type: "bridge_status", state: "connecting" });
    const display = displayBridgeUrl(bridgeUrl);
    return new Promise((resolve, reject) => {
      const ws = new WebSocket(bridgeUrl);
      socket = ws;
      let settled = false;
      let opened = false;
      let failed = false;
      const fail = (state: "error" | "offline", message: string): void => {
        if (failed) {
          return;
        }
        failed = true;
        reportBridgeError(message, state);
      };
      const timer = window.setTimeout(() => {
        if (settled) {
          return;
        }
        settled = true;
        fail(
          "error",
          "Timed out connecting to vpl-bridge at " + display +
            ". Check that relay and vpl-bridge are running."
        );
        reject(new Error("bridge connection timed out"));
        try {
          ws.close();
        } catch {
          // ignore close errors
        }
      }, 5000);

      ws.onopen = () => {
        if (settled) {
          return;
        }
        settled = true;
        opened = true;
        clearTimeout(timer);
        post({ type: "bridge_status", state: "connected" });
        resolve();
      };
      ws.onerror = () => {
        if (opened) {
          return;
        }
        if (!settled) {
          settled = true;
          clearTimeout(timer);
        }
        fail(
          "error",
          "Cannot reach vpl-bridge at " + display +
            ". Check that relay and vpl-bridge are running."
        );
        reject(new Error("bridge connection failed"));
      };
      ws.onclose = () => {
        if (!settled) {
          settled = true;
          clearTimeout(timer);
          fail(
            "error",
            "Cannot reach vpl-bridge at " + display +
              ". Check that relay and vpl-bridge are running."
          );
          reject(new Error("bridge connection closed"));
        } else if (opened) {
          fail("offline", "Bridge connection closed. Check relay/vpl-bridge and run again.");
        }
        if (pending) {
          const current = pending;
          pending = null;
          clearTimeout(current.timer);
          current.reject(new Error("bridge connection closed"));
        }
      };
      ws.onmessage = (event) => handleSocketMessage(String(event.data));
    });
  }

  function installConsole(): void {
    const nativeLog = console.log.bind(console);
    const nativeWarn = console.warn.bind(console);
    const nativeError = console.error.bind(console);
    console.log = (...args: unknown[]) => {
      post({ type: "output", text: args.map(formatValue).join(" ") });
      nativeLog(...args);
    };
    console.warn = (...args: unknown[]) => {
      post({ type: "output", text: args.map(formatValue).join(" ") });
      nativeWarn(...args);
    };
    console.error = (...args: unknown[]) => {
      post({ type: "error", text: args.map(formatValue).join(" ") });
      nativeError(...args);
    };
  }

  installConsole();

  window.addEventListener("error", (event) => {
    reportAppError(new Error(event.message || "runtime error"));
  });
  window.addEventListener("unhandledrejection", (event) => {
    reportAppError(event.reason);
  });
  window.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      post({ type: "stage_escape" });
    }
  });

  window.addEventListener("message", (event: MessageEvent) => {
    const data = event.data as RunMessage | null;
    if (!data || typeof data !== "object") {
      return;
    }
    if (data.type === "preview") {
      if (!started) {
        renderComponents(data.components);
      }
      return;
    }
    if (data.type !== "run" || started) {
      return;
    }
    started = true;
    if (typeof data.bridgeUrl !== "string" || typeof data.code !== "string") {
      reportError(new Error("invalid run message"));
      return;
    }
    renderComponents(data.components);
    const connection = connect(data.bridgeUrl);
    connectionPromise = connection;
    connection.catch(() => {});
    const moq = {
      publish(namespace: string, track: string, text: string): Promise<unknown> {
        return enqueue({ type: "publish", namespace, track, text });
      },
      subscribe(namespace: string, track: string): Promise<unknown> {
        return enqueue({ type: "subscribe", namespace, track });
      },
      onMessage(namespace: string, track: string, callback: MessageHandler): void {
        handlers.push({ namespace, track, callback });
      },
    };
    try {
      const body = '"use strict";\nlet lastMessage = "";\n' + data.code + "\n";
      const factory = new Function("moq", "say", "ui", body);
      factory(moq, say, ui);
      post({ type: "app_status", state: "running" });
    } catch (error) {
      reportAppError(error);
    }
  });
})();
