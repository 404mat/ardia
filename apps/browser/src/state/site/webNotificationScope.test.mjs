import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.__DEV__ = false;
const posted = [];
const removed = [];
let permission = "granted";
let postFails = false;
globalThis.acTestNativeModules = {
  ArdiaNotifications: {
    notificationPermission: () => Promise.resolve(permission),
    requestNotificationPermission: () => Promise.resolve(false),
    removeNotifications: (ids) => (removed.push(...ids), Promise.resolve()),
    openNotificationSettings: () => Promise.resolve(),
    addListener: () => ({ remove() {} }),
    postNotification: (options) => (posted.push(options), Promise.resolve(postFails ? { icon: "none", errorCode: 1 } : { id: options.id, icon: "none" })),
  },
};
await import("../../test-native/index.ts");

const { useBrowser } = await import("../browser/store.ts");
const model = await import("../browser/model.ts");
const { closeWebKitNotification, closeWebNotification, handleWebNotificationResponse, showWebNotification } = await import("./webNotifications.ts");

const S = () => useBrowser.getState();
const tabAt = (url, profileId) => {
  const windowId = S().createWindow(profileId ? { url, profileId } : { url });
  return model.activeTabId(S(), windowId);
};
async function settle() {
  for (let tick = 0; tick < 20; tick++) await new Promise((resolve) => setTimeout(resolve, 0));
}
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

test("a tagged notification replaces the same profile's earlier one from any tab of that origin, and never another profile's", async () => {
  S().hydrate({});
  const work = S().createProfile({ name: "Work" });
  const first = tabAt("https://chat.example/");
  const second = tabAt("https://chat.example/");
  const elsewhere = tabAt("https://chat.example/", work);
  const base = posted.length;
  showWebNotification(first, notification(first, "https://chat.example", "c1", "inbox"));
  await until(() => posted.length === base + 1);
  showWebNotification(second, notification(second, "https://chat.example", "c2", "inbox"));
  await until(() => posted.length === base + 2);
  showWebNotification(elsewhere, notification(elsewhere, "https://chat.example", "c3", "inbox"));
  await until(() => posted.length === base + 3);
  const [one, two, other] = posted.slice(base).map((p) => p.id);
  assert.equal(one, two, "the same profile's tag replaces in place");
  assert.notEqual(one, other, "another profile's tag is its own notification");
  for (const id of [one, other]) assert.ok(!id.includes("/"), `a Mac id carries no path separator: ${id}`);

  removed.length = 0;
  handleWebNotificationResponse({ id: one, action: "close", tabId: first, data: { engineId: "c1" } });
  closeWebNotification(second, "c2", "https://chat.example");
  assert.deepEqual(removed, [one], "an answer to the replaced notification leaves its replacement open");
  closeWebNotification(elsewhere, "c3", "https://chat.example");
  assert.deepEqual(removed, [one, other]);
});

test("an untagged Mac id stays filename-safe whatever the origin and page id hold", async () => {
  S().hydrate({});
  const a = tabAt("https://a.example:8443/");
  const base = posted.length;
  showWebNotification(a, notification(a, "https://a.example:8443", "../../x/y"));
  await until(() => posted.length === base + 1);
  const [id] = posted.slice(base).map((p) => p.id);
  assert.ok(id.startsWith("web:"));
  assert.ok(!id.includes("/"), id);
  removed.length = 0;
  closeWebNotification(a, "../../x/y", "https://a.example:8443");
  assert.deepEqual(removed, [id]);
});

test("a WebKit persistent notification closes from any tab of the same profile and origin, never across either", async () => {
  S().hydrate({});
  const work = S().createProfile({ name: "Work" });
  const shower = tabAt("https://w.example/");
  const sibling = tabAt("https://w.example/");
  const stranger = tabAt("https://x.example/");
  const otherProfile = tabAt("https://w.example/", work);
  const persistent = "wk-nabc12345-7";
  const base = posted.length;
  showWebNotification(shower, notification(shower, "https://w.example", persistent));
  await until(() => posted.length === base + 1);
  const [id] = posted.slice(base).map((p) => p.id);

  removed.length = 0;
  closeWebNotification(stranger, persistent, "https://x.example");
  closeWebNotification(otherProfile, persistent, "https://w.example");
  closeWebNotification(sibling, persistent);
  assert.deepEqual(removed, [], "another origin, another profile or an unverified origin can't close it");
  closeWebNotification(sibling, persistent, "https://w.example");
  assert.deepEqual(removed, [id], "a sibling tab of the same profile and origin closes it");

  const page = "wk-nabc12345-t3-p1";
  showWebNotification(shower, notification(shower, "https://w.example", page));
  await until(() => posted.length === base + 2);
  removed.length = 0;
  closeWebNotification(sibling, page, "https://w.example");
  assert.deepEqual(removed, [], "a page notification stays scoped to the tab that showed it");
});

test("a refused permission, a failed post or a closed tab forgets the notification", async () => {
  S().hydrate({});
  const a = tabAt("https://a.example/");
  removed.length = 0;

  permission = "notDetermined";
  showWebNotification(a, notification(a, "https://a.example", "p1"));
  await settle();
  permission = "granted";
  closeWebNotification(a, "p1", "https://a.example");
  assert.deepEqual(removed, [], "nothing was shown, so nothing is left to close");

  postFails = true;
  const base = posted.length;
  showWebNotification(a, notification(a, "https://a.example", "p2"));
  await until(() => posted.length === base + 1);
  await settle();
  postFails = false;
  closeWebNotification(a, "p2", "https://a.example");
  assert.deepEqual(removed, [], "a failed post leaves nothing behind");

  showWebNotification(a, notification(a, "https://a.example", "p3"));
  await until(() => posted.length === base + 2);
  const [live] = posted.slice(base + 1).map((p) => p.id);
  S().closeTab(a);
  await until(() => removed.includes(live));
  removed.length = 0;
  closeWebNotification(a, "p3", "https://a.example");
  assert.deepEqual(removed, [], "a closed tab's notifications are already gone");
});

test("a WebKit persistent notification remains dismissible by a sibling tab after the source tab closes", async () => {
  S().hydrate({});
  const shower = tabAt("https://p.example/");
  const sibling = tabAt("https://p.example/");
  const persistent = "wk-nabc12345-99";
  const base = posted.length;
  showWebNotification(shower, notification(shower, "https://p.example", persistent));
  await until(() => posted.length === base + 1);
  const [id] = posted.slice(base).map((p) => p.id);
  removed.length = 0;
  S().closeTab(shower);
  await settle();
  assert.deepEqual(removed, [], "closing the source tab leaves the persistent notification visible");
  closeWebNotification(sibling, persistent, "https://p.example");
  assert.deepEqual(removed, [id], "a sibling tab of the same profile and origin can still dismiss it");
});

test("evicting the oldest tracked notification past the 500-entry limit removes it from macOS", async () => {
  S().hydrate({});
  const a = tabAt("https://evict-a.example/");
  const b = tabAt("https://evict-b.example/");
  const base = posted.length;
  showWebNotification(a, notification(a, "https://evict-a.example", "first"));
  await until(() => posted.length === base + 1);
  const [firstId] = posted.slice(base).map((p) => p.id);
  removed.length = 0;
  for (let i = 1; i <= 500; i++) {
    const t = i % 2 === 0 ? a : b;
    const o = i % 2 === 0 ? "https://evict-a.example" : "https://evict-b.example";
    showWebNotification(t, notification(t, o, `e${i}`));
  }
  await until(() => removed.includes(firstId));
  assert.ok(removed.includes(firstId), "the evicted notification is removed from macOS");
});
