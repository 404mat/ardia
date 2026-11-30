import { hostOf } from "@ardia/core";
import { isWebPageUrl } from "../../lib/url";
import { readDocument, saveDocument } from "../../platform/documents";

export type TypedRedirect = {
  url: string;
  targetUrl: string;
  title: string;
  favicon: string | null;
  visits: number;
  lastVisit: number;
};

export const TYPED_REDIRECTS_DOCUMENT = "omnibox-redirects.json";
const MAX_REDIRECTS_PER_PROFILE = 500;

export const NO_TYPED_REDIRECTS: TypedRedirect[] = [];

export const normalizeRedirectUrl = (url: string) => url.replace(/^(https?:\/\/[^/?#]*)(?=[?#]|$)/i, "$1/");
const newestFirst = (a: TypedRedirect, b: TypedRedirect) => b.lastVisit - a.lastVisit;

let byEngine: Record<string, TypedRedirect[]> | null = null;
const listeners = new Set<() => void>();

function notify() {
  for (const listener of listeners) listener();
}

export function subscribeTypedRedirects(listener: () => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

function parseEntry(raw: unknown): TypedRedirect | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Record<string, unknown>;
  if (typeof r.url !== "string" || typeof r.targetUrl !== "string") return null;
  if (!isWebPageUrl(r.url) || !isWebPageUrl(r.targetUrl)) return null;
  const url = normalizeRedirectUrl(r.url);
  const host = hostOf(url);
  const targetHost = hostOf(r.targetUrl);
  if (!host || !targetHost || host === targetHost) return null;
  const title = typeof r.title === "string" ? r.title : "";
  const favicon = typeof r.favicon === "string" ? r.favicon : null;
  const visits = typeof r.visits === "number" && Number.isFinite(r.visits) && r.visits > 0 ? Math.floor(r.visits) : 1;
  const lastVisit = typeof r.lastVisit === "number" && Number.isFinite(r.lastVisit) && r.lastVisit > 0 ? r.lastVisit : 0;
  return { url, targetUrl: r.targetUrl, title, favicon, visits, lastVisit };
}

function load(): Record<string, TypedRedirect[]> {
  if (byEngine) return byEngine;
  byEngine = {};
  try {
    const parsed = JSON.parse(readDocument(TYPED_REDIRECTS_DOCUMENT) ?? "null") as { profiles?: unknown } | null;
    const profiles = parsed && typeof parsed.profiles === "object" && parsed.profiles ? (parsed.profiles as Record<string, unknown>) : {};
    for (const [engine, rows] of Object.entries(profiles)) {
      if (!Array.isArray(rows)) continue;
      const seen = new Set<string>();
      const valid: TypedRedirect[] = [];
      for (const raw of rows) {
        const entry = parseEntry(raw);
        if (!entry || seen.has(entry.url)) continue;
        seen.add(entry.url);
        valid.push(entry);
      }
      if (valid.length) byEngine[engine] = valid.sort(newestFirst).slice(0, MAX_REDIRECTS_PER_PROFILE);
    }
  } catch {}
  return byEngine;
}

function persist() {
  if (!byEngine) return;
  saveDocument(TYPED_REDIRECTS_DOCUMENT, JSON.stringify({ version: 1, profiles: byEngine }));
}

export function typedRedirectsForEngine(engine: string | null): TypedRedirect[] {
  if (engine === null) return NO_TYPED_REDIRECTS;
  return load()[engine] ?? NO_TYPED_REDIRECTS;
}

export function upsertTypedRedirect(engine: string, entry: { url: string; targetUrl: string; title: string; favicon: string | null; now: number; countVisit: boolean }) {
  const map = load();
  const prev = map[engine] ?? NO_TYPED_REDIRECTS;
  const idx = prev.findIndex((r) => r.url === entry.url);
  const existing = idx >= 0 ? prev[idx]! : undefined;
  const nextTitle = entry.title || existing?.title || "";
  const nextFavicon = entry.favicon ?? existing?.favicon ?? null;
  if (existing && !entry.countVisit && existing.targetUrl === entry.targetUrl && existing.title === nextTitle && existing.favicon === nextFavicon) return;
  const updated: TypedRedirect = {
    url: entry.url,
    targetUrl: entry.targetUrl,
    title: nextTitle,
    favicon: nextFavicon,
    visits: existing ? existing.visits + (entry.countVisit ? 1 : 0) : 1,
    lastVisit: entry.countVisit ? entry.now : (existing?.lastVisit ?? entry.now),
  };
  const next = idx >= 0 ? [...prev.slice(0, idx), updated, ...prev.slice(idx + 1)] : [updated, ...prev];
  next.sort(newestFirst);
  map[engine] = next.slice(0, MAX_REDIRECTS_PER_PROFILE);
  persist();
  notify();
}

export function removeTypedRedirects(engine: string, urls: readonly string[]) {
  if (!urls.length) return;
  const map = load();
  const prev = map[engine];
  if (!prev?.length) return;
  const gone = new Set(urls.map(normalizeRedirectUrl));
  const kept = prev.filter((r) => !gone.has(r.url) && !gone.has(normalizeRedirectUrl(r.targetUrl)));
  if (kept.length === prev.length) return;
  if (kept.length) map[engine] = kept;
  else delete map[engine];
  persist();
  notify();
}

export function clearTypedRedirects(engine: string, since?: number, until = Infinity) {
  const map = load();
  const prev = map[engine];
  if (!prev?.length) return;
  const from = since ?? -Infinity;
  const kept = since === undefined && until === Infinity ? [] : prev.filter((r) => r.lastVisit < from || r.lastVisit > until);
  if (kept.length === prev.length) return;
  if (kept.length) map[engine] = kept;
  else delete map[engine];
  persist();
  notify();
}

export function forgetTypedRedirectsProfile(engine: string) {
  const map = load();
  if (!Object.hasOwn(map, engine)) return;
  delete map[engine];
  persist();
  notify();
}

export function resetTypedRedirectsStoreForTests() {
  byEngine = null;
}
