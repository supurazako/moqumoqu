import {
  loadMoqumoquWasm,
  MoqtWebTransportClient,
} from "./moqt-webtransport.js";

const params = new URLSearchParams(window.location.search);
const namespace = params.get("namespace") || "moqumoqu";
const track = params.get("track") || "text";
const wtUrl = params.get("wt") || `https://${window.location.hostname}:14435/`;
const name = "Browser-" + Math.floor(Math.random() * 0xffff).toString(16).padStart(4, "0");

const statusDot = document.getElementById("statusDot");
const statusText = document.getElementById("statusText");
const identity = document.getElementById("identity");
const messages = document.getElementById("messages");
const sendForm = document.getElementById("sendForm");
const textInput = document.getElementById("textInput");
const sendButton = document.getElementById("sendButton");
const errorLine = document.getElementById("errorLine");
const endpoint = document.getElementById("endpoint");

identity.textContent = `You are ${name}`;
endpoint.textContent = `WebTransport: ${wtUrl} · namespace: ${namespace} · track: ${track}`;

let client = null;

function setStatus(state, detail = "") {
  statusText.textContent = detail ? `${state} (${detail})` : state;
  statusDot.dataset.state = state;
  const ready = state === "connected";
  textInput.disabled = !ready;
  sendButton.disabled = !ready;
}

function showError(message) {
  errorLine.hidden = false;
  errorLine.textContent = message;
}

function clearError() {
  errorLine.hidden = true;
  errorLine.textContent = "";
}

function appendMessage(message) {
  const item = document.createElement("li");
  item.className = "message";
  const body = document.createElement("span");
  body.textContent = message.text;
  const meta = document.createElement("span");
  meta.className = "message-meta";
  meta.textContent = `${namespace}/${track} · group ${message.groupId}`;
  item.append(body, meta);
  messages.appendChild(item);
  while (messages.children.length > 100) {
    messages.removeChild(messages.firstChild);
  }
  messages.scrollTop = messages.scrollHeight;
}

async function loadCertificateHash() {
  const response = await fetch("./cert.der");
  if (!response.ok) {
    throw new Error(`could not fetch cert.der (${response.status})`);
  }
  const der = await response.arrayBuffer();
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", der));
  return [{ algorithm: "sha-256", value: digest }];
}

async function start() {
  try {
    clearError();
    await loadMoqumoquWasm();
    const serverCertificateHashes = await loadCertificateHash();
    client = new MoqtWebTransportClient({
      url: wtUrl,
      serverCertificateHashes,
      namespace,
      track,
      onStatus: setStatus,
      onMessage: appendMessage,
    });
    sendForm.addEventListener("submit", async (event) => {
      event.preventDefault();
      const text = textInput.value.trim();
      if (!text) {
        return;
      }
      clearError();
      try {
        await client.publish(`${name}: ${text}`);
        textInput.value = "";
      } catch (error) {
        showError(String(error?.message ?? error));
      }
    });
    await client.connect();
  } catch (error) {
    setStatus("error", String(error?.message ?? error));
    showError(`Cannot connect over WebTransport: ${error?.message ?? error}`);
  }
}

start();
