import { hostOf, pageKey, withRootSlash } from "@ardia/core";
import { readDocument, saveDocument } from "../../platform/documents";

export type TypedRedirect = {
  url: string;
  targetUrl: string;
  title: string;
  favicon: string | null;
  visits: number;
  lastVisit: number;
};

export type RedirectVisit = { url: string; targetUrl: string; title: string; favicon: string | null; at: number; countsVisit: boolean };

export const TYPED_REDIRECTS_DOCUMENT = "omnibox-redirects.json";
export const MAX_REDIRECTS_PER_PROFILE = 500;
export const MAX_REDIRECT_PROFILES = 256;
export const MAX_REDIRECT_URL_BYTES = 8192;
export const MAX_REDIRECT_TITLE_CHARS = 1024;
export const MAX_REDIRECTS_DOCUMENT_BYTES = 16 * 1024 * 1024;
const MAX_VISITS = 0xffff_ffff;

export const NO_TYPED_REDIRECTS: TypedRedirect[] = [];

export const normalizeRedirectUrl = withRootSlash;

function utf8Bytes(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
      bytes += 4;
      i++;
    } else bytes += 3;
  }
  return bytes;
}

const boundedUrl = (value: unknown): string | null => (typeof value === "string" && value !== "" && value.length <= MAX_REDIRECT_URL_BYTES && utf8Bytes(value) <= MAX_REDIRECT_URL_BYTES ? value : null);

function boundedTitle(title: string): string {
  if (title.length <= MAX_REDIRECT_TITLE_CHARS) return title;
  return Array.from(title).slice(0, MAX_REDIRECT_TITLE_CHARS).join("");
}

export const isHttpUrl = (url: string) => /^https?:\/\//i.test(url);

const positive = (value: unknown): number | null => (typeof value === "number" && Number.isFinite(value) && value > 0 ? value : null);

export function leavesTheSite(url: string, targetUrl: string): boolean {
  if (!isHttpUrl(url) || !isHttpUrl(targetUrl)) return false;
  const host = hostOf(url);
  const target = hostOf(targetUrl);
  return !!host && !!target && host !== target;
}

const newestFirst = (rows: TypedRedirect[]) => rows.sort((a, b) => b.lastVisit - a.lastVisit).slice(0, MAX_REDIRECTS_PER_PROFILE);

function parseEntry(raw: unknown): TypedRedirect | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const r = raw as Record<string, unknown>;
  const typed = boundedUrl(r.url);
  const targetUrl = boundedUrl(r.targetUrl);
  if (!typed || !targetUrl) return null;
  const url = normalizeRedirectUrl(typed);
  if (utf8Bytes(url) > MAX_REDIRECT_URL_BYTES || !leavesTheSite(url, targetUrl)) return null;
  const title = typeof r.title === "string" ? boundedTitle(r.title) : "";
  const icon = boundedUrl(r.favicon);
  const favicon = icon && isHttpUrl(icon) ? icon : null;
  const visits = positive(r.visits);
  const lastVisit = positive(r.lastVisit);
  return {
    url,
    targetUrl,
    title,
    favicon,
    visits: visits === null ? 1 : Math.max(1, Math.min(Math.floor(visits), MAX_VISITS)),
    lastVisit: lastVisit === null ? 0 : Math.floor(Math.min(lastVisit, Number.MAX_SAFE_INTEGER)),
  };
}

export function parseTypedRedirects(text: string | null): Map<string, TypedRedirect[]> {
  const profiles = new Map<string, TypedRedirect[]>();
  if (!text || text.length > MAX_REDIRECTS_DOCUMENT_BYTES) return profiles;
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return profiles;
  }
  const listed = parsed && typeof parsed === "object" ? (parsed as { profiles?: unknown }).profiles : null;
  if (!listed || typeof listed !== "object" || Array.isArray(listed)) return profiles;
  let taken = 0;
  for (const [engine, rows] of Object.entries(listed as Record<string, unknown>)) {
    if (taken++ >= MAX_REDIRECT_PROFILES) break;
    if (!Array.isArray(rows)) continue;
    const seen = new Set<string>();
    const valid: TypedRedirect[] = [];
    for (const raw of rows) {
      const entry = parseEntry(raw);
      if (!entry || seen.has(entry.url)) continue;
      seen.add(entry.url);
      valid.push(entry);
    }
    if (valid.length) profiles.set(engine, newestFirst(valid));
  }
  return profiles;
}

export function serializeTypedRedirects(profiles: ReadonlyMap<string, TypedRedirect[]>): string {
  return JSON.stringify({ version: 1, profiles: Object.fromEntries(profiles) });
}

let byEngine: Map<string, TypedRedirect[]> | null = null;
const listeners = new Set<() => void>();

function notify() {
  for (const listener of listeners) listener();
}

export function subscribeTypedRedirects(listener: () => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

function load(): Map<string, TypedRedirect[]> {
  if (byEngine) return byEngine;
  let text: string | null = null;
  try {
    text = readDocument(TYPED_REDIRECTS_DOCUMENT) ?? null;
  } catch {}
  byEngine = parseTypedRedirects(text);
  return byEngine;
}

function changed() {
  if (!byEngine) return;
  void Promise.resolve(saveDocument(TYPED_REDIRECTS_DOCUMENT, serializeTypedRedirects(byEngine))).catch(() => {});
  notify();
}

export function typedRedirectsForEngine(engine: string | null): TypedRedirect[] {
  if (engine === null) return NO_TYPED_REDIRECTS;
  return load().get(engine) ?? NO_TYPED_REDIRECTS;
}

export function hasTypedRedirect(engine: string, url: string): boolean {
  const key = pageKey(normalizeRedirectUrl(url));
  return typedRedirectsForEngine(engine).some((row) => pageKey(row.url) === key);
}

export function upsertTypedRedirect(engine: string, visit: RedirectVisit): boolean {
  const url = normalizeRedirectUrl(visit.url);
  if (utf8Bytes(url) > MAX_REDIRECT_URL_BYTES || utf8Bytes(visit.targetUrl) > MAX_REDIRECT_URL_BYTES || !leavesTheSite(url, visit.targetUrl)) return false;
  const map = load();
  if (!map.has(engine) && map.size >= MAX_REDIRECT_PROFILES) return false;
  const prev = map.get(engine) ?? NO_TYPED_REDIRECTS;
  const at = prev.findIndex((r) => r.url === url);
  const existing = at >= 0 ? prev[at] : undefined;
  const title = visit.title ? boundedTitle(visit.title) : (existing?.title ?? "");
  const offered = visit.favicon !== null ? boundedUrl(visit.favicon) : null;
  const favicon = (offered && isHttpUrl(offered) ? offered : null) ?? existing?.favicon ?? null;
  if (existing && !visit.countsVisit && existing.targetUrl === visit.targetUrl && existing.title === title && existing.favicon === favicon) return false;
  const updated: TypedRedirect = {
    url,
    targetUrl: visit.targetUrl,
    title,
    favicon,
    visits: existing ? Math.min(existing.visits + (visit.countsVisit ? 1 : 0), MAX_VISITS) : 1,
    lastVisit: visit.countsVisit ? visit.at : (existing?.lastVisit ?? visit.at),
  };
  const next = at >= 0 ? prev.map((r, i) => (i === at ? updated : r)) : [updated, ...prev];
  map.set(engine, newestFirst(next));
  changed();
  return true;
}

function retain(engine: string, keep: (row: TypedRedirect) => boolean): boolean {
  const map = load();
  const prev = map.get(engine);
  if (!prev?.length) return false;
  const kept = prev.filter(keep);
  if (kept.length === prev.length) return false;
  if (kept.length) map.set(engine, kept);
  else map.delete(engine);
  changed();
  return true;
}

export function removeTypedRedirects(engine: string, urls: readonly string[]) {
  if (!urls.length) return;
  const gone = new Set(urls.map((url) => pageKey(normalizeRedirectUrl(url))));
  retain(engine, (row) => !gone.has(pageKey(row.url)) && !gone.has(pageKey(normalizeRedirectUrl(row.targetUrl))));
}

export function clearTypedRedirects(engine: string, since?: number, until = Infinity) {
  const from = since ?? -Infinity;
  retain(engine, (row) => row.lastVisit < from || row.lastVisit > until);
}

export function forgetTypedRedirectsProfile(engine: string) {
  const map = load();
  if (!map.delete(engine)) return;
  changed();
}

export function resetTypedRedirectsStoreForTests() {
  byEngine = null;
}
