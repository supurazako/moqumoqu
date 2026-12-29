const canvas = document.getElementById("screen") as HTMLCanvasElement;
const context = canvas.getContext("2d")!;
const seqEl = document.getElementById("seq")!;
const publishedEl = document.getElementById("published")!;
const receivedEl = document.getElementById("received")!;
const stateEl = document.getElementById("state")!;
const toggleButton = document.getElementById("toggle") as HTMLButtonElement;

let running = true;

function setRunning(value: boolean): void {
  running = value;
  toggleButton.textContent = running ? "Pause" : "Resume";
  stateEl.textContent = running ? "streaming" : "paused";
}

toggleButton.addEventListener("click", async () => {
  const response = await fetch("/api/stream", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ running: !running }),
  });
  if (response.ok) {
    const data = (await response.json()) as { running: boolean };
    setRunning(data.running);
  }
});

const events = new EventSource("/events");
events.onmessage = (event) => {
  const message = JSON.parse(event.data) as {
    type: "status" | "frame";
    seq?: number;
    width?: number;
    height?: number;
    pixels?: string;
    published?: number;
    received?: number;
    running?: boolean;
  };
  if (typeof message.published === "number") {
    publishedEl.textContent = String(message.published);
  }
  if (typeof message.received === "number") {
    receivedEl.textContent = String(message.received);
  }
  if (typeof message.running === "boolean") {
    setRunning(message.running);
  }
  if (message.type !== "frame" || !message.width || !message.height || !message.pixels) {
    return;
  }
  if (canvas.width !== message.width || canvas.height !== message.height) {
    canvas.width = message.width;
    canvas.height = message.height;
  }
  const binary = atob(message.pixels);
  const bytes = new Uint8ClampedArray(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  context.putImageData(new ImageData(bytes, message.width, message.height), 0, 0);
  seqEl.textContent = String(message.seq ?? "-");
};
