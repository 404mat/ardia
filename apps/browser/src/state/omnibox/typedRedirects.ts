import { hostOf } from "@ardia/core";
import { useSyncExternalStore } from "react";
import { engineProfile, isIncognitoProfile } from "../browser/model";
import { useBrowser, type BrowserState } from "../browser/store";
import { searchEngines } from "../settings/settings";
import { navigationOf } from "../tabs/pageSession";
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
  recordTypedRedirectVisit,
  removeTypedRedirects,
  resetTypedRedirectsStoreForTests,
  subscribeTypedRedirects,
  TYPED_REDIRECTS_DOCUMENT,
  typedRedirectsForEngine,
  updateTypedRedirectLanding,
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

type TypedLoad = { url: string; engine: string; at: number; chosen: boolean; shownBefore: string; loading: boolean };
type Landing = { url: string; targetUrl: string; engine: string; document: string; until: number };
export type CommitReport = { url: string; title: string; committedUrl: string | undefined; committedAt: number | undefined; isLoading?: boolean };
export type TypedLoadStart = { shownBefore?: string; navigationBefore?: number; at?: number };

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

const documentOfUrl = (url: string) => normalizeRedirectUrl(url).replace(/#.*$/, "");

function isSearch(s: BrowserState, url: string): boolean {
  if (carriesQuery(url)) return true;
  const lower = url.toLowerCase();
  return searchEngines(s.settings).some((engine) => {
    const prefix = engine.url.split("%s")[0]!.toLowerCase();
    return engine.url.includes("%s") && /^https?:\/\/[^/?#]+[/?#]/.test(prefix) && lower.length > prefix.length && lower.startsWith(prefix);
  });
}

export function typedLoadStart(tabId: string): TypedLoadStart {
  const tab = useBrowser.getState().tabs[tabId];
  return { shownBefore: tab?.url ?? "", navigationBefore: navigationOf(tab)?.seq, at: Date.now() };
}

export function noteTypedLoad(tabId: string | null | undefined, url: string, start: TypedLoadStart = {}) {
  if (!tabId) return;
  typedLoads.delete(tabId);
  landings.delete(tabId);
  const s = useBrowser.getState();
  const tab = s.tabs[tabId];
  const nav = navigationOf(tab);
  if (!tab || !nav || nav.seq === start.navigationBefore || !suggestingHistory(s) || isIncognitoProfile(tab.profileId) || !isHttpUrl(url) || isSearch(s, url)) return;
  const typed = normalizeRedirectUrl(url);
  const shownBefore = start.shownBefore ?? "";
  if (documentOfUrl(nav.url) !== documentOfUrl(typed) || (shownBefore && documentOfUrl(shownBefore) === documentOfUrl(typed))) return;
  const at = start.at ?? Date.now();
  dropExpired(at);
  const engine = engineProfile(s, tab.profileId);
  typedLoads.set(tabId, { url: typed, engine, at, chosen: hasTypedRedirect(engine, url), shownBefore, loading: false });
}

function usableTitle(title: string, url: string, targetUrl: string) {
  const shown = reportedTitle(title, url);
  return shown === targetUrl || shown === url || shown === targetUrl.replace(/^https?:\/\//i, "") ? "" : shown;
}

const timedDocument = (page: CommitReport) => (typeof page.committedAt === "number" && page.committedAt > 0 ? page.committedAt : null);

function documentOf(page: CommitReport): string | null {
  const at = timedDocument(page);
  if (at !== null) return `at:${at}`;
  return page.committedUrl ? `url:${page.committedUrl}` : null;
}

function startedByTypedLoad(load: TypedLoad, page: CommitReport, landed: string): boolean {
  const at = timedDocument(page);
  if (at !== null) return at > load.at;
  return landed !== load.shownBefore;
}

function updateLanding(tabId: string, landing: Landing, title: string, favicon: string | null) {
  if (!title && !favicon) return;
  if (updateTypedRedirectLanding(landing.engine, landing.url, landing.targetUrl, { title, favicon })) return;
  if (!typedRedirectsForEngine(landing.engine).some((r) => r.url === landing.url && r.targetUrl === landing.targetUrl)) landings.delete(tabId);
}

function settle(tabId: string, load: TypedLoad, page: CommitReport, landed: string, document: string, now: number) {
  typedLoads.delete(tabId);
  const s = useBrowser.getState();
  const tab = s.tabs[tabId];
  if (now - load.at > TYPED_INTENT_MS || !tab || !suggestingHistory(s) || isIncognitoProfile(tab.profileId)) return;
  const consent = consentNow();
  if (load.chosen) noteTypedRedirectChosen(consent);
  if (!leavesTheSite(load.url, landed)) return;
  if (timedDocument(page) === null && load.shownBefore && !leavesTheSite(load.shownBefore, landed)) return;
  const title = usableTitle(page.title, page.url, landed);
  if (!recordTypedRedirectVisit(load.engine, { url: load.url, targetUrl: landed, title, favicon: null, at: now })) return;
  noteTypedRedirectRecorded(consent);
  landings.set(tabId, { url: load.url, targetUrl: landed, engine: load.engine, document, until: now + LANDING_SETTLE_MS });
}

export function noteTypedRedirectCommit(tabId: string, page: CommitReport, now = Date.now()) {
  if (!typedLoads.size && !landings.size) return;
  const document = documentOf(page);
  const landing = landings.get(tabId);
  if (landing && (document === null || landing.document !== document)) landings.delete(tabId);
  else if (landing) {
    if (now > landing.until) return void landings.delete(tabId);
    return updateLanding(tabId, landing, usableTitle(page.title, page.url, landing.targetUrl), null);
  }
  const load = typedLoads.get(tabId);
  if (!load) return;
  const landed = page.committedUrl || page.url;
  if (document !== null && landed && !isBlankAddress(landed) && startedByTypedLoad(load, page, landed)) return settle(tabId, load, page, landed, document, now);
  if (page.isLoading) load.loading = true;
  else if (load.loading && page.isLoading === false) typedLoads.delete(tabId);
}

export function noteTypedRedirectFavicon(tabId: string, favicon: string, now = Date.now()) {
  const landing = landings.get(tabId);
  if (!landing) return;
  if (now > landing.until) return void landings.delete(tabId);
  const shown = useBrowser.getState().tabs[tabId]?.url ?? "";
  if (isHttpUrl(favicon) && hostOf(shown) === hostOf(landing.targetUrl)) updateLanding(tabId, landing, "", favicon);
}

export function dropTypedLoad(tabId: string) {
  typedLoads.delete(tabId);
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
