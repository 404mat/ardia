import type { WebNotification } from "../../platform/tabs";
import { confirm } from "../../platform/dialogs";
import {
  notificationPermission,
  openNotificationSettings,
  postNotification,
  removeNotifications,
  requestNotificationPermission,
  type NotificationResponse,
} from "../../platform/notifications";
import { useBrowser } from "../browser/store";
import { engineProfile } from "../browser/model";
import { focus, switchToTab } from "../browser/actions";
import { webviews } from "../../platform/webviews";
import { webKitNotificationAction } from "../../platform/webkit";
import { withDeadline } from "../../lib/deadline";
import { isSilenced } from "../tabs/mute";
import { noteNotificationShown } from "../automation/notificationEvents";
import { noteWebNotificationFromShim } from "../telemetry/webNotificationCounts";
import { recordWebNotificationPost } from "../telemetry/webNotificationFailures";
import { consentToken, type ConsentToken } from "../telemetry/choice";
import { noteWebNotificationClicked } from "../telemetry/notificationRequestCounts";

type ShownNotification = { engineId: string; tabId: string; origin: string; profile: string };

const shown = new Map<string, ShownNotification>();
const SHOWN_KEPT = 500;

const part = encodeURIComponent;

const macId = (tabId: string, profile: string, n: WebNotification) =>
  n.tag ? `web:t:${part(profile)}:${part(n.origin)}:${part(n.tag)}` : `web:u:${part(tabId)}:${part(n.origin)}:${part(n.id)}`;

const isPersistentWebKitId = (engineId: string) => /^wk-n[0-9a-z]+-\d+$/.test(engineId);

function profileOfTab(tabId: string): string | undefined {
  const s = useBrowser.getState();
  const tab = s.tabs[tabId];
  return tab ? engineProfile(s, tab.profileId) : undefined;
}

function remember(id: string, entry: ShownNotification) {
  shown.delete(id);
  shown.set(id, entry);
  for (const [kept, dropped] of shown) {
    if (shown.size <= SHOWN_KEPT) break;
    shown.delete(kept);
    if (__DEV__) received.delete(kept);
    void removeNotifications([kept]);
    if (dropped.engineId.startsWith("wk-")) void webKitNotificationAction(dropped.engineId, "close").catch(() => {});
    else void webviews.get(dropped.tabId)?.notificationAction(dropped.engineId, "close");
  }
}

function forget(id: string, entry: ShownNotification) {
  if (shown.get(id) !== entry) return;
  shown.delete(id);
  if (__DEV__) received.delete(id);
}

const postFailed = (result: unknown) => !!result && typeof result === "object" && !(result as { id?: unknown }).id;

const received = new Map<string, WebNotification>();
const RECEIVED_KEPT = 50;
if (__DEV__) (globalThis as { acWebNotifications?: unknown }).acWebNotifications = { received: () => [...received.values()] };

function noteReceived(id: string, n: WebNotification) {
  received.delete(id);
  received.set(id, n);
  for (const id of received.keys()) {
    if (received.size <= RECEIVED_KEPT) break;
    received.delete(id);
  }
}

export const showWebNotification = (tabId: string, n: WebNotification) => showStampedWebNotification(tabId, n, consentToken());

export function showStampedWebNotification(tabId: string, n: WebNotification, consent: ConsentToken | null) {
  noteWebNotificationFromShim();
  const s = useBrowser.getState();
  const tab = s.tabs[tabId];
  const window = tab ? s.windows[tab.windowId] : undefined;
  if (!tab || !window || window.kind === "private") return void webviews.get(tabId)?.notificationAction(n.id, "close");
  const profile = engineProfile(s, tab.profileId);
  const id = macId(tabId, profile, n);
  if (__DEV__) noteReceived(id, n);
  const entry: ShownNotification = { engineId: n.id, tabId, origin: n.origin, profile };
  remember(id, entry);
  let site = n.origin;
  try {
    site = new URL(n.origin).host;
  } catch {}
  void ensureNotificationPermission(tab.windowId).then(async (allowed) => {
    if (!allowed) return forget(id, entry);
    if (shown.get(id) !== entry) return;
    const icon = n.icon ? await iconFor(tabId, n.icon) : undefined;
    if (shown.get(id) !== entry) return;
    const now = useBrowser.getState();
    const current = now.tabs[tabId];
    noteNotificationShown(tabId, n);
    const posted = postNotification({
      id,
      title: n.title,
      body: n.body,
      subtitle: site,
      silent: n.silent || (!!current && isSilenced(now, current)),
      icon,
      tabId,
      windowId: tab.windowId,
      origin: n.origin,
      dismissible: true,
      data: { engineId: n.id },
    });
    void posted.then(
      (result) => postFailed(result) && forget(id, entry),
      () => forget(id, entry),
    );
    void recordWebNotificationPost(
      posted,
      { titleLength: n.title.length, bodyLength: n.body.length, iconRequested: !!n.icon, iconSent: !!icon },
      consent,
    );
  });
}

const ICON_PIXELS = 128;
const ICON_TIMEOUT_MS = 3000;

async function iconFor(tabId: string, url: string): Promise<string | undefined> {
  const view = webviews.get(tabId);
  if (!view) return undefined;
  const image = await withDeadline(view.downloadImage(url, ICON_PIXELS).catch(() => null), ICON_TIMEOUT_MS, null);
  return image?.uri ?? undefined;
}

function closeShown(owns: (entry: ShownNotification) => boolean) {
  for (const [id, entry] of shown) {
    if (!owns(entry)) continue;
    shown.delete(id);
    if (__DEV__) received.delete(id);
    void removeNotifications([id]);
  }
}

export function closeWebNotification(tabId: string, engineId: string, origin?: string) {
  if (isPersistentWebKitId(engineId)) {
    const profile = profileOfTab(tabId);
    if (origin === undefined || profile === undefined) return;
    return closeShown((entry) => entry.engineId === engineId && entry.origin === origin && entry.profile === profile);
  }
  closeShown((entry) => entry.tabId === tabId && entry.engineId === engineId && (origin === undefined || entry.origin === origin));
}

function forgetClosedTabs(tabs: Record<string, unknown>) {
  for (const [id, entry] of shown) {
    if (tabs[entry.tabId] || isPersistentWebKitId(entry.engineId)) continue;
    shown.delete(id);
    if (__DEV__) received.delete(id);
    void removeNotifications([id]);
  }
}

useBrowser.subscribeTo(["tabs"], (s, prev) => {
  if (s.tabs !== prev.tabs && shown.size) forgetClosedTabs(s.tabs);
});

export function closeWebKitNotification(engineId: string) {
  if (engineId.startsWith("wk-")) closeShown((entry) => entry.engineId === engineId);
}

export function handleWebNotificationResponse({ id, action, tabId, data }: NotificationResponse): boolean {
  if (!id.startsWith("web:")) return false;
  const engineId = (data as { engineId?: string } | null)?.engineId;
  const entry = shown.get(id);
  if (engineId && entry?.engineId === engineId && entry.tabId === tabId) shown.delete(id);
  const tab = tabId ? useBrowser.getState().tabs[tabId] : undefined;
  if (tab && action === "click") {
    noteWebNotificationClicked();
    switchToTab(tab.id);
    focus(tab.windowId);
  }
  if (!engineId) return true;
  const inTab = () => (tab ? webviews.get(tab.id)?.notificationAction(engineId, action) : undefined);
  if (engineId.startsWith("wk-")) void webKitNotificationAction(engineId, action).catch(inTab);
  else void inTab();
  return true;
}

let asked = false;

export async function ensureNotificationPermission(windowId?: string): Promise<boolean> {
  const status = await notificationPermission();
  if (status === "granted" || status === "provisional") return true;
  if (status === "notDetermined") return requestNotificationPermission();
  if (asked) return false;
  asked = true;
  const { confirmed } = await confirm({
    title: "Ardia Needs Notifications Permission",
    message: "You need to open System Settings to give Ardia permission to show you Notifications.",
    confirmTitle: "Open System Settings",
    cancelTitle: "Not Now",
    windowId,
  });
  if (confirmed) void openNotificationSettings();
  return false;
}

if (__DEV__) (globalThis as { acNotifications?: unknown }).acNotifications = { shown };
