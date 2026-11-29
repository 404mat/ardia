import { useEffect } from "react";
import { create } from "zustand";
import { webviewMount, webviews } from "../../platform/webviews";
import { withDeadline } from "../../lib/deadline";
import { useBrowser } from "../browser/store";
import { useMedia } from "./media";

const MAX_PIXELS = 256;
const MAX_ENTRIES = 24;
export const ARTWORK_TIMEOUT_MS = 12_000;

type Route = { tabId: string; document: string; mount: object | undefined; url: string };
type Entry = { uri: string | null; at: number; tabId: string; document: string };

const useArtworks = create<{ entries: Record<string, Entry> }>()(() => ({ entries: {} }));
const inflight = new Map<string, Route>();

export const documentOf = (url: string) => {
  const hash = url.indexOf("#");
  return hash < 0 ? url : url.slice(0, hash);
};

const keyOf = (route: Pick<Route, "tabId" | "document" | "url">) => `${route.tabId}\n${route.document}\n${route.url}`;

function routeOf(tabId: string, url: string): Route | null {
  const tab = useBrowser.getState().tabs[tabId];
  if (!tab) return null;
  return { tabId, document: documentOf(tab.url), mount: webviewMount(tabId), url };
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
    const entries = { ...s.entries, [key]: { uri, at: Date.now(), tabId: route.tabId, document: route.document } };
    const keys = Object.keys(entries).sort((a, b) => entries[a]!.at - entries[b]!.at);
    for (const old of keys.slice(0, Math.max(0, keys.length - MAX_ENTRIES))) delete entries[old];
    return { entries };
  });
}

export function requestArtwork(tabId: string, url: string) {
  const route = routeOf(tabId, url);
  if (!route) return;
  const key = keyOf(route);
  if (inflight.has(key) || useArtworks.getState().entries[key]) return;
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
  const document = useBrowser((s) => {
    const tab = s.tabs[tabId];
    return tab ? documentOf(tab.url) : null;
  });
  const uri = useArtworks((s) => (url && document !== null ? (s.entries[keyOf({ tabId, document, url })]?.uri ?? null) : null));
  useEffect(() => {
    if (url && document !== null) requestArtwork(tabId, url);
  }, [tabId, url, document]);
  return uri;
}

function forgetStale() {
  const tabs = useBrowser.getState().tabs;
  const sessions = useMedia.getState().sessions;
  for (const [key, route] of inflight) {
    const tab = tabs[route.tabId];
    if (!tab || documentOf(tab.url) !== route.document || sessions[route.tabId]?.artwork !== route.url) inflight.delete(key);
  }
  const entries = useArtworks.getState().entries;
  const gone = Object.keys(entries).filter((key) => {
    const entry = entries[key]!;
    const tab = tabs[entry.tabId];
    return !tab || documentOf(tab.url) !== entry.document;
  });
  if (!gone.length) return;
  const next = { ...entries };
  for (const key of gone) delete next[key];
  useArtworks.setState({ entries: next });
}

useBrowser.subscribeTo(["tabs"], (s, prev) => {
  if (s.tabs !== prev.tabs) forgetStale();
});

useMedia.subscribe((s, prev) => {
  if (s.sessions !== prev.sessions) forgetStale();
});
