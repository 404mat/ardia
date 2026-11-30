import { hostOf } from "@ardia/core";
import { useSyncExternalStore } from "react";
import { isWebPageUrl } from "../../lib/url";
import { changedIds } from "../browser/changes";
import { engineProfile, isIncognitoProfile } from "../browser/model";
import { useBrowser, type BrowserState } from "../browser/store";
import {
  clearTypedRedirects,
  forgetTypedRedirectsProfile,
  NO_TYPED_REDIRECTS,
  normalizeRedirectUrl,
  removeTypedRedirects,
  resetTypedRedirectsStoreForTests,
  subscribeTypedRedirects,
  TYPED_REDIRECTS_DOCUMENT,
  typedRedirectsForEngine,
  upsertTypedRedirect,
  type TypedRedirect,
} from "./typedRedirectsStore";

export {
  clearTypedRedirects,
  forgetTypedRedirectsProfile,
  NO_TYPED_REDIRECTS,
  removeTypedRedirects,
  TYPED_REDIRECTS_DOCUMENT,
  typedRedirectsForEngine,
  type TypedRedirect,
};

const REDIRECT_WINDOW_MS = 20_000;
const SETTLE_WINDOW_MS = 10_000;

type TypedIntent = { url: string; host: string; engine: string; at: number };
type SettlingIntent = { url: string; engine: string; until: number };

const intents = new Map<string, TypedIntent>();
const settling = new Map<string, SettlingIntent>();

export function typedRedirectsOf(s: Pick<BrowserState, "profiles" | "settings">, profileId: string): TypedRedirect[] {
  if (s.settings?.commandBarHistory === false || isIncognitoProfile(profileId)) return NO_TYPED_REDIRECTS;
  return typedRedirectsForEngine(engineProfile(s, profileId));
}

export function useTypedRedirects(profileId: string | null): TypedRedirect[] {
  const engine = useBrowser((s) => (profileId === null || isIncognitoProfile(profileId) ? null : engineProfile(s, profileId)));
  return useSyncExternalStore(
    subscribeTypedRedirects,
    () => typedRedirectsForEngine(engine),
    () => NO_TYPED_REDIRECTS,
  );
}

function dropExpired(now: number) {
  for (const [tabId, intent] of intents) if (now - intent.at > REDIRECT_WINDOW_MS) intents.delete(tabId);
  for (const [tabId, intent] of settling) if (now > intent.until) settling.delete(tabId);
}

export function recordTypedRedirect(tabId: string | null | undefined, url: string, now = Date.now()) {
  if (!tabId || !isWebPageUrl(url)) return;
  const s = useBrowser.getState();
  if (s.settings?.commandBarHistory === false) return;
  const tab = s.tabs[tabId];
  if (!tab || isIncognitoProfile(tab.profileId)) return;
  const host = hostOf(url);
  if (!host) return;
  dropExpired(now);
  settling.delete(tabId);
  intents.set(tabId, { url: normalizeRedirectUrl(url), host, engine: engineProfile(s, tab.profileId), at: now });
}

export function startTypedRedirects(now: () => number = Date.now) {
  return useBrowser.subscribeTo(["tabs"], (s, prev) => {
    if (s.tabs === prev.tabs || (!intents.size && !settling.size)) return;
    const t = now();
    for (const id of changedIds(s.tabs, prev.tabs)) {
      const tab = s.tabs[id];
      const intent = intents.get(id);
      if (intent) {
        if (!tab || t - intent.at > REDIRECT_WINDOW_MS || isIncognitoProfile(tab.profileId) || s.settings?.commandBarHistory === false) {
          intents.delete(id);
          continue;
        }
        if (!isWebPageUrl(tab.url)) continue;
        const targetHost = hostOf(tab.url);
        if (!targetHost || targetHost === intent.host) continue;
        intents.delete(id);
        upsertTypedRedirect(intent.engine, { url: intent.url, targetUrl: tab.url, title: tab.title, favicon: tab.favicon, now: t, countVisit: true });
        settling.set(id, { url: intent.url, engine: intent.engine, until: t + SETTLE_WINDOW_MS });
        continue;
      }
      const active = settling.get(id);
      if (!active) continue;
      if (!tab || t > active.until || isIncognitoProfile(tab.profileId) || s.settings?.commandBarHistory === false) {
        settling.delete(id);
        continue;
      }
      if (!isWebPageUrl(tab.url)) continue;
      const targetHost = hostOf(tab.url);
      if (!targetHost || targetHost === hostOf(active.url)) continue;
      upsertTypedRedirect(active.engine, { url: active.url, targetUrl: tab.url, title: tab.title, favicon: tab.favicon, now: t, countVisit: false });
    }
  });
}

export function resetTypedRedirectsForTests() {
  resetTypedRedirectsStoreForTests();
  intents.clear();
  settling.clear();
}
