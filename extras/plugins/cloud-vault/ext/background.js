import { createEngine } from "./engine.js";
import { relay } from "./relay.js";

const bridge = globalThis.ardiaPluginBridge;
const run = createEngine(globalThis.crypto);
const TICK_MS = 15_000;
const RETRY_MS = 1_000;

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function cryptoLoop() {
  for (;;) {
    let job;
    try {
      job = await bridge.request("crypto.wait", {});
    } catch {
      await pause(RETRY_MS);
      continue;
    }
    if (!job || typeof job.id !== "number" || typeof job.op !== "string") continue;
    try {
      bridge.send("crypto.result", { id: job.id, ok: true, result: await run(job.op, job.args) });
    } catch (error) {
      bridge.send("crypto.result", { id: job.id, ok: false, error: String((error && error.message) || error) });
    }
  }
}

async function focused(tab) {
  if (!tab || !tab.active) return false;
  try {
    const window = await chrome.windows.get(tab.windowId);
    return Boolean(window.focused);
  } catch {
    return false;
  }
}

const handle = relay({
  request: (topic, payload) => bridge.request(topic, payload),
  send: (topic, payload) => bridge.send(topic, payload),
  focused,
});

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (sender.id !== chrome.runtime.id || !sender.tab) return false;
  handle(message, sender).then(sendResponse, () => sendResponse({ ok: false, reason: "Cloud Vault isn't available right now" }));
  return true;
});

bridge.on("autofill.offer", async (payload) => {
  const itemId = payload && typeof payload.itemId === "string" ? payload.itemId : "";
  const [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  if (!itemId || !tab || typeof tab.id !== "number" || !tab.url) return;
  const sender = { url: tab.url, frameId: 0, tabActive: await focused(tab) };
  const answer = await bridge.request("autofill.fill", { sender, itemId }).catch(() => null);
  if (!answer || answer.ok !== true) return;
  const expectOrigin = new URL(tab.url).origin;
  chrome.tabs
    .sendMessage(tab.id, { type: "fill", expectOrigin, username: answer.username, password: answer.password, totp: answer.totp }, { frameId: 0 })
    .catch(() => {});
});

setInterval(() => bridge.send("tick", {}), TICK_MS);
bridge.send("hello", { version: chrome.runtime.getManifest().version });
cryptoLoop();
