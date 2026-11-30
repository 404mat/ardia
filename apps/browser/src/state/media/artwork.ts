import { useEffect } from "react";
import { create } from "zustand";
import { onWebviewsChanged, webviewMount, webviews } from "../../platform/webviews";
import { withDeadline } from "../../lib/deadline";
import { useBrowser } from "../browser/store";
import { onPageDocumentChanged, pageDocumentOf } from "../engines/pageDocuments";
import { useMedia } from "./media";

const MAX_PIXELS = 256;
const MAX_ENTRIES = 24;
export const ARTWORK_TIMEOUT_MS = 12_000;

type Route = { tabId: string; document: string; mount: object | undefined; url: string };
type Entry = { uri: string | null; at: number; tabId: string; document: string; mount: object | undefined };

const useArtworks = create<{ entries: Record<string, Entry>; epoch: number }>()(() => ({ entries: {}, epoch: 0 }));
const inflight = new Map<string, Route>();

export const documentOf = (url: string) => {
  const hash = url.indexOf("#");
  return hash < 0 ? url : url.slice(0, hash);
};

const committedDocumentOf = (tabId: string, url: string) => `${pageDocumentOf(tabId)}\n${documentOf(url)}`;

const keyOf = (route: Pick<Route, "tabId" | "document" | "url">) => `${route.tabId}\n${route.document}\n${route.url}`;

function routeOf(tabId: string, url: string): Route | null {
  const tab = useBrowser.getState().tabs[tabId];
  if (!tab) return null;
  return { tabId, document: committedDocumentOf(tabId, tab.url), mount: webviewMount(tabId), url };
}

function stillCurrent(route: Route): boolean {
  const now = routeOf(route.tabId, route.url);
  return (
    !!now &&
    now.document === route.document &&
    now.mount === route.mount &&
    useMedia.getState().sessions[route.tabId]?.artwork === route.url
  );
}

function store(key: string, route: Route, uri: string | null) {
  useArtworks.setState((s) => {
    const entries = { ...s.entries, [key]: { uri, at: Date.now(), tabId: route.tabId, document: route.document, mount: route.mount } };
    const keys = Object.keys(entries).sort((a, b) => entries[a]!.at - entries[b]!.at);
    for (const old of keys.slice(0, Math.max(0, keys.length - MAX_ENTRIES))) delete entries[old];
    return { entries };
  });
}

export function requestArtwork(tabId: string, url: string) {
  const route = routeOf(tabId, url);
  if (!route) return;
  const key = keyOf(route);
  if (inflight.get(key)?.mount === route.mount || useArtworks.getState().entries[key]) return;
  const view = webviews.get(tabId);
  if (!view?.fetchMediaArtwork) return;
  inflight.set(key, route);
  let request: Promise<{ uri: string } | null>;
  try {
    request = view.fetchMediaArtwork(url, MAX_PIXELS);
  } catch {
    request = Promise.resolve(null);
  }
  void withDeadline(request.catch(() => null), ARTWORK_TIMEOUT_MS, undefined).then((image) => {
    if (inflight.get(key) !== route) return;
    inflight.delete(key);
    if (image === undefined || !stillCurrent(route)) return;
    store(key, route, typeof image?.uri === "string" ? image.uri : null);
  });
}

export function artworkFor(tabId: string, url: string | null | undefined): string | null {
  if (!url) return null;
  const route = routeOf(tabId, url);
  return route ? (useArtworks.getState().entries[keyOf(route)]?.uri ?? null) : null;
}

export function useArtwork(tabId: string, url: string | null | undefined): string | null {
  const address = useBrowser((s) => s.tabs[tabId]?.url ?? null);
  const epoch = useArtworks((s) => s.epoch);
  const key = url && address !== null ? keyOf({ tabId, document: committedDocumentOf(tabId, address), url }) : null;
  const uri = useArtworks((s) => (key ? (s.entries[key]?.uri ?? null) : null));
  useEffect(() => {
    if (url && key) requestArtwork(tabId, url);
  }, [tabId, url, key, epoch]);
  return uri;
}

function forgetStale() {
  const tabs = useBrowser.getState().tabs;
  const sessions = useMedia.getState().sessions;
  const documentNow = (tabId: string) => {
    const tab = tabs[tabId];
    return tab ? committedDocumentOf(tabId, tab.url) : null;
  };
  for (const [key, route] of inflight) {
    if (documentNow(route.tabId) !== route.document || sessions[route.tabId]?.artwork !== route.url || webviewMount(route.tabId) !== route.mount) {
      inflight.delete(key);
    }
  }
  const entries = useArtworks.getState().entries;
  const gone = Object.keys(entries).filter((key) => {
    const entry = entries[key]!;
    return documentNow(entry.tabId) !== entry.document || (entry.uri === null && webviewMount(entry.tabId) !== entry.mount);
  });
  if (!gone.length) return;
  const next = { ...entries };
  for (const key of gone) delete next[key];
  useArtworks.setState({ entries: next });
}

function retryAfterRebind() {
  forgetStale();
  useArtworks.setState((s) => ({ epoch: s.epoch + 1 }));
}

useBrowser.subscribeTo(["tabs"], (s, prev) => {
  if (s.tabs !== prev.tabs) forgetStale();
});

useMedia.subscribe((s, prev) => {
  if (s.sessions !== prev.sessions) forgetStale();
});

onPageDocumentChanged(retryAfterRebind);
onWebviewsChanged(retryAfterRebind);
