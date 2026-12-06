import { engineHost, normalizeBrandColor, searchUrl, validSearchTemplate, validateBrandColor, type SearchEngine } from "./engines.ts";
import { hostOf, searchUrlFor } from "./omnibox.ts";

export type SiteSearch = { host: string; name: string; url: string; keyword?: string };

export type CustomSiteSearch = {
  id: string;
  name: string;
  keyword: string;
  url: string;
  brandColor?: string;
};

export type SiteSearchInput = {
  name: string;
  keyword: string;
  url: string;
  brandColor?: string;
};

export function customSiteSearchFrom(raw: unknown): CustomSiteSearch | null {
  if (!raw || typeof raw !== "object") return null;
  const { id, name, keyword, url, brandColor } = raw as Record<string, unknown>;
  if (typeof id !== "string" || !id.trim() || typeof name !== "string" || !name.trim() || typeof keyword !== "string" || !keyword.trim() || /\s/.test(keyword.trim()) || !validSearchTemplate(url)) {
    return null;
  }
  const normalized = normalizeBrandColor(brandColor);
  const base: CustomSiteSearch = { id, name: name.trim(), keyword: keyword.trim().toLowerCase(), url: url.trim() };
  return normalized ? { ...base, brandColor: normalized } : base;
}

export const customSiteSearchesFrom = (raw: unknown): CustomSiteSearch[] =>
  Array.isArray(raw) ? raw.flatMap((s) => customSiteSearchFrom(s) ?? []) : [];

export function validateSiteSearch(
  input: SiteSearchInput,
  sites: readonly CustomSiteSearch[],
  engines: readonly SearchEngine[],
  ignoreId?: string,
): string | null {
  const name = input.name.trim();
  const keyword = input.keyword.trim().toLowerCase();
  const url = input.url.trim();
  if (!name) return "Enter a name.";
  if (!keyword) return "Enter a shortcut.";
  if (/\s/.test(keyword)) return "The shortcut can't contain spaces.";
  if (!/^https?:\/\/[^/?#\s]+/i.test(url)) return "Enter a URL that starts with http:// or https://.";
  if (!url.includes("%s")) return "The URL must contain %s where the search terms go.";
  const colorError = validateBrandColor(input.brandColor);
  if (colorError) return colorError;
  if (sites.some((s) => s.id !== ignoreId && s.keyword.trim().toLowerCase() === keyword)) {
    return `“${keyword}” is already used by another site search.`;
  }
  if (engines.some((e) => e.custom && e.keyword.trim().toLowerCase() === keyword)) {
    return `“${keyword}” is already used by another search engine.`;
  }
  return null;
}

export function makeCustomSiteSearch(input: SiteSearchInput, id: string): CustomSiteSearch {
  const brandColor = normalizeBrandColor(input.brandColor);
  const base: CustomSiteSearch = { id, name: input.name.trim(), keyword: input.keyword.trim().toLowerCase(), url: input.url.trim() };
  return brandColor ? { ...base, brandColor } : base;
}

const POPULAR_SITE_SEARCHES: readonly SiteSearch[] = [
  { host: "youtube.com", name: "YouTube", url: "https://www.youtube.com/results?search_query=%s" },
  { host: "wikipedia.org", name: "Wikipedia", url: "https://en.wikipedia.org/w/index.php?search=%s" },
  { host: "github.com", name: "GitHub", url: "https://github.com/search?q=%s" },
  { host: "amazon.com", name: "Amazon", url: "https://www.amazon.com/s?k=%s" },
  { host: "reddit.com", name: "Reddit", url: "https://www.reddit.com/search/?q=%s" },
  { host: "x.com", name: "X", url: "https://x.com/search?q=%s" },
  { host: "twitter.com", name: "X", url: "https://x.com/search?q=%s" },
  { host: "stackoverflow.com", name: "Stack Overflow", url: "https://stackoverflow.com/search?q=%s" },
  { host: "npmjs.com", name: "npm", url: "https://www.npmjs.com/search?q=%s" },
  { host: "maps.google.com", name: "Google Maps", url: "https://www.google.com/maps/search/%s", keyword: "maps" },
  { host: "drive.google.com", name: "Google Drive", url: "https://drive.google.com/drive/search?q=%s", keyword: "drive" },
  { host: "mail.google.com", name: "Gmail", url: "https://mail.google.com/mail/u/0/#search/%s", keyword: "gmail" },
  { host: "imdb.com", name: "IMDb", url: "https://www.imdb.com/find/?q=%s" },
  { host: "open.spotify.com", name: "Spotify", url: "https://open.spotify.com/search/%s" },
  { host: "linkedin.com", name: "LinkedIn", url: "https://www.linkedin.com/search/results/all/?keywords=%s" },
  { host: "ebay.com", name: "eBay", url: "https://www.ebay.com/sch/i.html?_nkw=%s" },
  { host: "pinterest.com", name: "Pinterest", url: "https://www.pinterest.com/search/pins/?q=%s" },
  { host: "news.ycombinator.com", name: "Hacker News", url: "https://hn.algolia.com/?q=%s" },
  { host: "developer.mozilla.org", name: "MDN", url: "https://developer.mozilla.org/en-US/search?q=%s" },
  { host: "figma.com", name: "Figma", url: "https://www.figma.com/files/search?q=%s" },
  { host: "notion.so", name: "Notion", url: "https://www.notion.so/search?q=%s" },
  { host: "apps.apple.com", name: "App Store", url: "https://www.apple.com/us/search/%s?src=serp" },
  { host: "translate.google.com", name: "Google Translate", url: "https://translate.google.com/?text=%s", keyword: "translate" },
];

export type SearchScope = {
  kind: "engine" | "site" | "history" | "provider";
  name: string;
  host: string;
  url: string;
  engineId?: string;
  providerId?: string;
  brandColor?: string;
};

export type KeywordProvider = { id: string; title: string; keyword: string; host?: string; url?: string };

type ScopeSources = {
  engines: readonly SearchEngine[];
  customSites?: readonly CustomSiteSearch[];
  sites?: readonly SiteSearch[];
  hosts?: readonly string[];
  providers?: readonly KeywordProvider[];
};

export function providerScope(text: string, providers: readonly KeywordProvider[] = []): SearchScope | null {
  if (!providers.length) return null;
  const t = text.trim().toLowerCase();
  if (!t || /\s/.test(t)) return null;
  const p = providers.find((x) => x.keyword.toLowerCase() === t);
  return p ? { kind: "provider", name: p.title, host: p.host ?? "", url: p.url ?? "", providerId: p.id } : null;
}

function normalize(text: string): string {
  return text.trim().toLowerCase().replace(/^[a-z]+:\/\//, "").replace(/^www\./, "").replace(/\/$/, "");
}

function siteLabel(host: string): string {
  const parts = host.split(".");
  return parts.length >= 2 ? parts[parts.length - 2]! : host;
}

function customSiteScope(s: CustomSiteSearch): SearchScope {
  const brandColor = normalizeBrandColor(s.brandColor);
  const scope: SearchScope = { kind: "site", name: s.name, host: engineHost(s), url: s.url };
  return brandColor ? { ...scope, brandColor } : scope;
}

function findCustomKeywordScope(
  text: string,
  normalized: string,
  engines: readonly SearchEngine[],
  customSites: readonly CustomSiteSearch[],
): SearchScope | null {
  const exact = text.trim().toLowerCase();
  const exactSite = customSites.find((s) => s.keyword.trim().toLowerCase() === exact);
  if (exactSite) return customSiteScope(exactSite);
  const exactEngine = engines.find((e) => e.custom && e.keyword.trim().toLowerCase() === exact);
  if (exactEngine) return engineScope(exactEngine);
  const normSite = customSites.find((s) => normalize(s.keyword) === normalized);
  if (normSite) return customSiteScope(normSite);
  const normEngine = engines.find((e) => e.custom && normalize(e.keyword) === normalized);
  return normEngine ? engineScope(normEngine) : null;
}

function findCustomHostScope(
  host: string,
  engines: readonly SearchEngine[],
  customSites: readonly CustomSiteSearch[],
): SearchScope | null {
  const site = customSites.find((s) => {
    const sHost = engineHost(s);
    return Boolean(sHost) && sHost === host;
  });
  if (site) return customSiteScope(site);
  const engine = engines.find((e) => {
    if (!e.custom) return false;
    const eHost = engineHost(e);
    return Boolean(eHost) && eHost === host;
  });
  return engine ? engineScope(engine) : null;
}

function findCustomLabelScope(
  t: string,
  host: string,
  engines: readonly SearchEngine[],
  customSites: readonly CustomSiteSearch[],
): SearchScope | null {
  if (t !== host || t.length < 3) return null;
  const site = customSites.find((s) => {
    const sHost = engineHost(s);
    return sHost.split(".").length === 2 && siteLabel(sHost) === t;
  });
  if (site) return customSiteScope(site);
  const engine = engines.find((e) => {
    if (!e.custom) return false;
    const eHost = engineHost(e);
    return eHost.split(".").length === 2 && siteLabel(eHost) === t;
  });
  return engine ? engineScope(engine) : null;
}

export function findScope(text: string, { engines, customSites = [], sites = POPULAR_SITE_SEARCHES, hosts = [], providers }: ScopeSources): SearchScope | null {
  const provider = providerScope(text, providers);
  if (provider) return provider;
  const t = normalize(text);
  if (!t || /\s/.test(t)) return null;
  const host = hostOf(`https://${t}`) || t;

  const customKeyword = findCustomKeywordScope(text, t, engines, customSites);
  if (customKeyword) return customKeyword;
  const customHost = findCustomHostScope(host, engines, customSites);
  if (customHost) return customHost;
  for (const e of engines) {
    if (e.custom) continue;
    const eHost = engineHost(e);
    if (e.keyword.toLowerCase() === host || eHost === host || (t.length >= 3 && t === siteLabel(eHost))) return engineScope(e);
  }
  for (const s of sites) {
    if (s.host === host || host.endsWith(`.${s.host}`) || s.keyword === t || (t === host && t.length >= 3 && s.host.split(".").length === 2 && siteLabel(s.host) === t)) {
      return { kind: "site", name: s.name, host: s.host, url: s.url };
    }
  }
  const customLabel = findCustomLabelScope(t, host, engines, customSites);
  if (customLabel) return customLabel;
  if (host.includes(".") && hosts.includes(host)) return { kind: "history", name: host, host, url: "" };
  return null;
}

function engineScope(e: SearchEngine): SearchScope {
  const brandColor = normalizeBrandColor(e.brandColor);
  const scope: SearchScope = { kind: "engine", name: e.name, host: engineHost(e), url: e.url, engineId: e.id };
  return brandColor ? { ...scope, brandColor } : scope;
}

export function scopedSearchUrl(scope: SearchScope, query: string, defaultEngine: Pick<SearchEngine, "url">): string {
  if (scope.kind === "history") return searchUrl(defaultEngine, `site:${scope.host} ${query.trim()}`);
  if (scope.kind === "provider" && !scope.url) return searchUrl(defaultEngine, query);
  return searchUrlFor(scope.url, query);
}

export function offeredSiteSearch(typed: string, completion: string, sources: ScopeSources): SearchScope | null {
  const t = typed.trim();
  if (!t || /\s/.test(t)) return null;
  const provider = providerScope(typed, sources.providers);
  if (provider) return provider;
  const customKeyword = findCustomKeywordScope(typed, normalize(typed), sources.engines, sources.customSites ?? []);
  if (customKeyword) return customKeyword;
  const completed = findScope(typed + completion, sources);
  const direct = findScope(typed, sources);
  if (direct && direct.kind !== "history" && (!completed || completed.kind === "history")) return direct;
  return completed;
}

export type SiteSearchKeyState = {
  typed: string;
  completion: string;
  scope: SearchScope | null;
  offered: SearchScope | null;
  scopeFrom: string;
};

type SiteSearchKeyModifiers = { shiftKey?: boolean; altKey?: boolean; metaKey?: boolean; ctrlKey?: boolean };

type SiteSearchKey =
  | { kind: "enter"; scope: SearchScope; from: string }
  | { kind: "leave"; text: string }
  | { kind: "accept"; text: string };

type KeywordBySpace = { keyword: string; from: string };

export function keywordBySpace(typed: string, next: string): KeywordBySpace | null {
  if (!typed.trim() || /\s$/.test(typed) || next !== `${typed} `) return null;
  return { keyword: typed, from: next };
}

export function asksForBackspace(scope: SearchScope | null): boolean {
  return !!scope;
}

export function siteSearchKey(key: string, modifiers: SiteSearchKeyModifiers, state: SiteSearchKeyState): SiteSearchKey | null {
  const { shiftKey, altKey, metaKey, ctrlKey } = modifiers;
  if (key === "Tab" && !shiftKey && !ctrlKey) {
    if (!state.scope && state.offered) return { kind: "enter", scope: state.offered, from: state.typed + state.completion };
    if (state.completion) return { kind: "accept", text: state.typed + state.completion };
    return null;
  }
  const plain = !shiftKey && !altKey && !metaKey && !ctrlKey;
  if (key === "Backspace" && plain && state.scope) return { kind: "leave", text: state.scopeFrom };
  return null;
}
