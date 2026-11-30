import { asciiHostOf, pageKey, withRootSlash } from "@ardia/core";
import { readDocument, saveDocument } from "../../platform/documents";

export type TypedRedirect = {
  url: string;
  targetUrl: string;
  title: string;
  favicon: string | null;
  visits: number;
  lastVisit: number;
};

export type RedirectVisit = { url: string; targetUrl: string; title: string; favicon: string | null; at: number };

export const TYPED_REDIRECTS_DOCUMENT = "omnibox-redirects.json";
export const TYPED_REDIRECTS_VERSION = 1;
export const MAX_REDIRECTS_PER_PROFILE = 500;
export const MAX_REDIRECT_PROFILES = 256;
export const MAX_REDIRECT_URL_BYTES = 8192;
export const MAX_REDIRECT_TITLE_CHARS = 1024;
export const MAX_REDIRECTS_DOCUMENT_BYTES = 16 * 1024 * 1024;
export const MAX_REDIRECTS_WRITE_BYTES = 8 * 1024 * 1024;
const MAX_VISITS = 0xffff_ffff;

export const NO_TYPED_REDIRECTS: TypedRedirect[] = [];

export const normalizeRedirectUrl = withRootSlash;

export function utf8Bytes(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length && (text.charCodeAt(i + 1) & 0xfc00) === 0xdc00) {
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

const HOST_CHARS = /^[\p{L}\p{N}\p{M}._~-]+$|^\[[0-9a-f:.]+\]$/iu;

export function isHttpUrl(url: string): boolean {
  if (!/^https?:\/\/[^/?#\s]/i.test(url) || /[\s\u0000-\u001f\u007f]/.test(url)) return false;
  const authority = /^https?:\/\/([^/?#]*)/i.exec(url)![1]!;
  if (authority.includes("@")) return false;
  const host = authority.replace(/:\d{1,5}$/, "");
  return HOST_CHARS.test(host);
}

const positive = (value: unknown): number | null => (typeof value === "number" && Number.isFinite(value) && value > 0 ? value : null);

export function leavesTheSite(url: string, targetUrl: string): boolean {
  if (!isHttpUrl(url) || !isHttpUrl(targetUrl)) return false;
  const host = asciiHostOf(url);
  const target = asciiHostOf(targetUrl);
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
  const visits = positive(r.visits);
  const lastVisit = positive(r.lastVisit);
  return {
    url,
    targetUrl,
    title,
    favicon: icon && isHttpUrl(icon) ? icon : null,
    visits: visits === null ? 1 : Math.max(1, Math.min(Math.floor(visits), MAX_VISITS)),
    lastVisit: lastVisit === null ? 0 : Math.floor(Math.min(lastVisit, Number.MAX_SAFE_INTEGER)),
  };
}

export type TypedRedirectsDocument = { profiles: Map<string, TypedRedirect[]>; writable: boolean };

export function readTypedRedirects(text: string | null): TypedRedirectsDocument {
  const profiles = new Map<string, TypedRedirect[]>();
  if (!text) return { profiles, writable: true };
  if (text.length > MAX_REDIRECTS_DOCUMENT_BYTES || utf8Bytes(text) > MAX_REDIRECTS_DOCUMENT_BYTES) return { profiles, writable: false };
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return { profiles, writable: true };
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return { profiles, writable: true };
  const version = (parsed as { version?: unknown }).version;
  if (version !== undefined && version !== TYPED_REDIRECTS_VERSION) return { profiles, writable: false };
  const listed = (parsed as { profiles?: unknown }).profiles;
  if (!listed || typeof listed !== "object" || Array.isArray(listed)) return { profiles, writable: true };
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
  return { profiles, writable: true };
}

export const parseTypedRedirects = (text: string | null) => readTypedRedirects(text).profiles;

export function serializeTypedRedirects(profiles: ReadonlyMap<string, TypedRedirect[]>): string {
  return JSON.stringify({ version: TYPED_REDIRECTS_VERSION, profiles: Object.fromEntries(profiles) });
}

function dropOldest(profiles: Map<string, TypedRedirect[]>, share: number) {
  const all = [...profiles.values()].flat().sort((a, b) => a.lastVisit - b.lastVisit);
  const gone = new Set(all.slice(0, Math.max(1, Math.ceil(all.length * share))));
  for (const [engine, rows] of profiles) {
    const kept = rows.filter((row) => !gone.has(row));
    if (kept.length) profiles.set(engine, kept);
    else profiles.delete(engine);
  }
}

export function writableTypedRedirects(profiles: Map<string, TypedRedirect[]>, limit = MAX_REDIRECTS_WRITE_BYTES): string {
  let text = serializeTypedRedirects(profiles);
  while (profiles.size && utf8Bytes(text) > limit) {
    dropOldest(profiles, 0.1);
    text = serializeTypedRedirects(profiles);
  }
  return text;
}

let byEngine: Map<string, TypedRedirect[]> | null = null;
let writable = true;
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
  const read = readTypedRedirects(text);
  byEngine = read.profiles;
  writable = read.writable;
  return byEngine;
}

function changed() {
  if (!byEngine) return;
  if (writable) void Promise.resolve(saveDocument(TYPED_REDIRECTS_DOCUMENT, writableTypedRedirects(byEngine))).catch(() => {});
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

export function recordTypedRedirectVisit(engine: string, visit: RedirectVisit): boolean {
  const url = normalizeRedirectUrl(visit.url);
  if (!writable || utf8Bytes(url) > MAX_REDIRECT_URL_BYTES || utf8Bytes(visit.targetUrl) > MAX_REDIRECT_URL_BYTES || !leavesTheSite(url, visit.targetUrl)) return false;
  const map = load();
  if (!map.has(engine) && map.size >= MAX_REDIRECT_PROFILES) return false;
  const prev = map.get(engine) ?? NO_TYPED_REDIRECTS;
  const at = prev.findIndex((r) => r.url === url);
  const existing = at >= 0 ? prev[at] : undefined;
  const sameLanding = existing?.targetUrl === visit.targetUrl;
  const offered = visit.favicon !== null ? boundedUrl(visit.favicon) : null;
  const updated: TypedRedirect = {
    url,
    targetUrl: visit.targetUrl,
    title: visit.title ? boundedTitle(visit.title) : sameLanding ? existing!.title : "",
    favicon: offered && isHttpUrl(offered) ? offered : sameLanding ? existing!.favicon : null,
    visits: existing ? Math.min(existing.visits + 1, MAX_VISITS) : 1,
    lastVisit: visit.at,
  };
  const next = at >= 0 ? prev.map((r, i) => (i === at ? updated : r)) : [updated, ...prev];
  map.set(engine, newestFirst(next));
  changed();
  return true;
}

export function updateTypedRedirectLanding(engine: string, url: string, targetUrl: string, landing: { title: string; favicon: string | null }): boolean {
  const rows = load().get(engine);
  const at = rows ? rows.findIndex((r) => r.url === url && r.targetUrl === targetUrl) : -1;
  if (!rows || at < 0) return false;
  const row = rows[at]!;
  const offered = landing.favicon !== null ? boundedUrl(landing.favicon) : null;
  const title = landing.title ? boundedTitle(landing.title) : row.title;
  const favicon = offered && isHttpUrl(offered) ? offered : row.favicon;
  if (title === row.title && favicon === row.favicon) return false;
  load().set(engine, rows.map((r, i) => (i === at ? { ...row, title, favicon } : r)));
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
  writable = true;
}
