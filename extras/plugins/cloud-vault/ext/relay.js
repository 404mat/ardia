const MAX_FIELD = 4096;

function originOf(url) {
  try {
    return new URL(url).origin;
  } catch {
    return null;
  }
}

const DOCUMENT_TOKEN = /^[A-Za-z0-9_-]{16,128}$/;

export function senderOf(sender, tabActive, document) {
  const url = typeof sender.url === "string" ? sender.url : "";
  const origin = originOf(url);
  if (!origin || (typeof sender.origin === "string" && sender.origin !== origin)) return null;
  const token = typeof document === "string" && DOCUMENT_TOKEN.test(document) ? document : null;
  return { url, frameId: typeof sender.frameId === "number" ? sender.frameId : -1, tabActive, document: token };
}

function text(value) {
  return typeof value === "string" ? value.slice(0, MAX_FIELD) : "";
}

export function relay(bridge) {
  return async function handle(message, sender) {
    if (!message || typeof message !== "object") return { ok: false, reason: "unknown request" };
    const who = senderOf(sender, await bridge.focused(sender.tab), message.document);
    if (!who) return { ok: false, reason: "Cloud Vault couldn't tell which page asked" };
    if (message.type === "query") return bridge.request("autofill.query", { sender: who });
    if (message.type === "fill") return bridge.request("autofill.fill", { sender: who, itemId: text(message.itemId) });
    if (message.type === "capture") {
      return bridge.request("autofill.capture", { sender: who, username: text(message.username), password: text(message.password) });
    }
    return { ok: false, reason: "unknown request" };
  };
}
