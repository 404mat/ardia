import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.__DEV__ = false;
const posted = [];
const removed = [];
globalThis.acTestNativeModules = {
  ArdiaNotifications: {
    notificationPermission: () => Promise.resolve("granted"),
    requestNotificationPermission: () => Promise.resolve(true),
    removeNotifications: (ids) => (removed.push(...ids), Promise.resolve()),
    openNotificationSettings: () => Promise.resolve(),
    addListener: () => ({ remove() {} }),
    postNotification: (options) => (posted.push(options), Promise.resolve({ id: options.id, icon: "none" })),
  },
};
await import("../../test-native/index.ts");

const { useBrowser } = await import("../browser/store.ts");
const model = await import("../browser/model.ts");
const { closeWebKitNotification, closeWebNotification, showWebNotification } = await import("./webNotifications.ts");

const S = () => useBrowser.getState();
const tabAt = (url) => {
  const windowId = S().createWindow({ url });
  return model.activeTabId(S(), windowId);
};
const notification = (tabId, origin, id, tag = "") => ({ id, title: "Hi", body: "There", icon: null, tag, silent: false, requireInteraction: false, origin, tabId, isMainFrame: true });

async function until(check) {
  for (let i = 0; i < 200 && !check(); i++) await new Promise((resolve) => setTimeout(resolve, 5));
  assert.ok(check());
}

test("a tab or origin closes only the notifications it showed, even when another tab's page picked the same id", async () => {
  S().hydrate({});
  const a = tabAt("https://a.example/");
  const b = tabAt("https://b.example/");
  const base = posted.length;
  showWebNotification(a, notification(a, "https://a.example", "n1"));
  showWebNotification(b, notification(b, "https://b.example", "n1"));
  await until(() => posted.length === base + 2);
  const [shownA, shownB] = posted.slice(base).map((p) => p.id);
  assert.notEqual(shownA, shownB, "the same page id in two tabs is two notifications");

  removed.length = 0;
  closeWebNotification(b, "n1", "https://a.example");
  closeWebNotification(b, "n2", "https://b.example");
  closeWebKitNotification("n1");
  assert.deepEqual(removed, [], "another origin, another id or the WebKit path can't close it");

  closeWebNotification(b, "n1", "https://b.example");
  assert.deepEqual(removed, [shownB], "tab B closes its own and leaves tab A's");
  closeWebNotification(a, "n1");
  assert.deepEqual(removed, [shownB, shownA], "tab A closes its own");
});

test("a tagged notification still replaces the same origin's earlier one, and only its owner closes it", async () => {
  S().hydrate({});
  const a = tabAt("https://chat.example/");
  const b = tabAt("https://other.example/");
  const base = posted.length;
  showWebNotification(a, notification(a, "https://chat.example", "a1", "inbox"));
  showWebNotification(b, notification(b, "https://other.example", "a1", "inbox"));
  await until(() => posted.length === base + 2);
  const [chat, other] = posted.slice(base).map((p) => p.id);
  assert.notEqual(chat, other, "a tag is scoped to its origin");
  removed.length = 0;
  closeWebNotification(b, "a1", "https://chat.example");
  assert.deepEqual(removed, []);
  closeWebNotification(a, "a1", "https://chat.example");
  assert.deepEqual(removed, [chat]);
});
