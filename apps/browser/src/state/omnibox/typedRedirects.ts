import { useSyncExternalStore } from "react";
import { engineProfile, isIncognitoProfile } from "../browser/model";
import { useBrowser, type BrowserState } from "../browser/store";
import { isBlankAddress, reportedTitle } from "../tabs/pendingAddress";
import { consentNow } from "../telemetry/choice";
import { noteTypedRedirectChosen, noteTypedRedirectRecorded } from "../telemetry/inlineCompletionCounts";
import {
  clearTypedRedirects,
  forgetTypedRedirectsProfile,
  hasTypedRedirect,
  isHttpUrl,
  leavesTheSite,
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

export const TYPED_INTENT_MS = 20_000;
export const LANDING_SETTLE_MS = 10_000;

type TypedLoad = { url: string; engine: string; at: number; chosen: boolean };
type Landing = { url: string; targetUrl: string; engine: string; documentAt: number; until: number };
export type CommitReport = { url: string; title: string; committedUrl: string | undefined; committedAt: number | undefined };

const typedLoads = new Map<string, TypedLoad>();
const landings = new Map<string, Landing>();

const suggestingHistory = (s: Pick<BrowserState, "settings">) => s.settings?.commandBarHistory !== false;

export function typedRedirectsOf(s: Pick<BrowserState, "profiles" | "settings">, profileId: string): TypedRedirect[] {
  if (!suggestingHistory(s) || isIncognitoProfile(profileId)) return NO_TYPED_REDIRECTS;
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
  for (const [tabId, load] of typedLoads) if (now - load.at > TYPED_INTENT_MS) typedLoads.delete(tabId);
  for (const [tabId, landing] of landings) if (now > landing.until) landings.delete(tabId);
}

const carriesQuery = (url: string) => /^[^#]*\?/.test(url);

export function noteTypedLoad(tabId: string | null | undefined, url: string, now = Date.now()) {
  if (!tabId) return;
  typedLoads.delete(tabId);
  landings.delete(tabId);
  const s = useBrowser.getState();
  const tab = s.tabs[tabId];
  if (!tab || !suggestingHistory(s) || isIncognitoProfile(tab.profileId) || !isHttpUrl(url) || carriesQuery(url)) return;
  dropExpired(now);
  const engine = engineProfile(s, tab.profileId);
  typedLoads.set(tabId, { url: normalizeRedirectUrl(url), engine, at: now, chosen: hasTypedRedirect(engine, url) });
}

function usableTitle(title: string, url: string, targetUrl: string) {
  const shown = reportedTitle(title, url);
  return shown === targetUrl || shown === url || shown === targetUrl.replace(/^https?:\/\//i, "") ? "" : shown;
}

function recordLanding(landing: Landing, title: string, favicon: string | null) {
  if (!title && !favicon) return;
  upsertTypedRedirect(landing.engine, { url: landing.url, targetUrl: landing.targetUrl, title, favicon, at: landing.documentAt, countsVisit: false });
}

export function noteTypedRedirectCommit(tabId: string, page: CommitReport, now = Date.now()) {
  const committedAt = page.committedAt;
  if (typeof committedAt !== "number" || !(committedAt > 0)) return;
  const landing = landings.get(tabId);
  if (landing && landing.documentAt !== committedAt) landings.delete(tabId);
  else if (landing) {
    if (now > landing.until) return void landings.delete(tabId);
    return recordLanding(landing, usableTitle(page.title, page.url, landing.targetUrl), null);
  }
  const load = typedLoads.get(tabId);
  const committedUrl = page.committedUrl;
  if (!load || committedAt < load.at || !committedUrl || isBlankAddress(committedUrl)) return;
  typedLoads.delete(tabId);
  const s = useBrowser.getState();
  const tab = s.tabs[tabId];
  if (now - load.at > TYPED_INTENT_MS || !tab || !suggestingHistory(s) || isIncognitoProfile(tab.profileId)) return;
  const consent = consentNow();
  if (load.chosen) noteTypedRedirectChosen(consent);
  if (!leavesTheSite(load.url, committedUrl)) return;
  const settled: Landing = { url: load.url, targetUrl: committedUrl, engine: load.engine, documentAt: committedAt, until: now + LANDING_SETTLE_MS };
  const title = usableTitle(page.title, page.url, committedUrl);
  if (!upsertTypedRedirect(load.engine, { url: load.url, targetUrl: committedUrl, title, favicon: null, at: now, countsVisit: true })) return;
  noteTypedRedirectRecorded(consent);
  landings.set(tabId, settled);
}

export function noteTypedRedirectFavicon(tabId: string, favicon: string, now = Date.now()) {
  const landing = landings.get(tabId);
  if (!landing) return;
  if (now > landing.until) return void landings.delete(tabId);
  if (isHttpUrl(favicon)) recordLanding(landing, "", favicon);
}

export const typedRedirectWatchSize = () => typedLoads.size + landings.size;

export function startTypedRedirects() {
  return useBrowser.subscribeTo(["tabs"], (s) => {
    if (!typedLoads.size && !landings.size) return;
    for (const id of typedLoads.keys()) if (!s.tabs[id]) typedLoads.delete(id);
    for (const id of landings.keys()) if (!s.tabs[id]) landings.delete(id);
  });
}

export function resetTypedRedirectsForTests() {
  resetTypedRedirectsStoreForTests();
  typedLoads.clear();
  landings.clear();
}
