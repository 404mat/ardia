export type ParsedOrigin = { scheme: "http" | "https"; host: string; port: number; origin: string };

export type MatchMode = "origin" | "site";

export type MatchTier = "exact" | "host" | "site";

const TIER_RANK: Record<MatchTier, number> = { exact: 3, host: 2, site: 1 };

const HOSTED_SUFFIXES = new Set([
  "github.io", "gitlab.io", "readthedocs.io", "ngrok.io", "com.io", "com.ai", "net.ai", "off.ai", "org.ai",
  "pages.dev", "workers.dev", "fly.dev", "vercel.app", "netlify.app", "web.app", "ngrok-free.app", "ondigitalocean.app",
  "firebaseapp.com", "herokuapp.com", "appspot.com", "blogspot.com", "amplifyapp.com", "myshopify.com", "wixsite.com",
  "wordpress.com", "onrender.com", "azurewebsites.net", "azurestaticapps.net", "cloudfront.net", "s3.amazonaws.com",
  "elasticbeanstalk.com", "glitch.me", "repl.co",
]);

const GENERIC_TLDS = new Set([
  "com", "org", "net", "edu", "gov", "mil", "int", "info", "biz", "io", "ai", "dev", "app", "page", "xyz", "tech",
  "online", "site", "store", "shop", "cloud", "blog",
]);

const COUNTRY_SECOND_LEVELS = new Map<string, string[]>(Object.entries({
  uk: ["co", "org", "ac", "gov", "me", "ltd", "plc", "net", "nhs", "police"],
  au: ["com", "net", "org", "asn", "id"],
  nz: ["co", "org", "net", "ac", "govt"],
  jp: ["co", "ne", "or", "ac", "go", "ad", "ed", "gr", "lg"],
  kr: ["co", "or", "go", "ac", "ne"],
  br: ["com", "net", "org"],
  cn: ["com", "net", "org", "gov", "edu"],
  hk: ["com", "org", "net", "edu", "gov"],
  tw: ["com", "org", "net", "edu", "gov"],
  sg: ["com", "net", "org", "edu", "gov"],
  in: ["co", "net", "org", "gov", "ac", "firm", "gen", "ind"],
  za: ["co", "org", "net", "ac", "gov"],
  mx: ["com", "org", "gob", "net", "edu"],
  ar: ["com", "org", "net"],
  tr: ["com", "org", "net"],
  il: ["co", "org", "ac", "net", "gov", "muni"],
  my: ["com", "net", "org", "edu", "gov"],
  ph: ["com", "net", "org"],
  vn: ["com", "net", "org"],
  id: ["co", "or", "ac", "go", "web"],
  th: ["co", "in", "or", "ac", "go"],
  at: ["co", "or", "ac", "gv"],
  ng: ["com", "org", "net", "edu", "gov"],
  pl: ["com", "net", "org"],
}));

const DEFAULT_PORTS: Record<string, number> = { http: 80, https: 443 };
const ORIGIN_PATTERN = /^(https?):\/\/(?:[^@/?#]*@)?(\[[0-9a-f:.]+\]|[^:/?#[\]@]+)(?::(\d{1,5}))?(?:[/?#]|$)/i;

export function parseOrigin(url: string): ParsedOrigin | null {
  const match = ORIGIN_PATTERN.exec(url.trim());
  if (!match) return null;
  const scheme = match[1].toLowerCase() as "http" | "https";
  const host = match[2].toLowerCase().replace(/\.$/, "");
  if (!host || host.includes("..") || /[\s%\\]/.test(host)) return null;
  const port = match[3] ? Number(match[3]) : DEFAULT_PORTS[scheme];
  if (!Number.isInteger(port) || port < 1 || port > 65535) return null;
  const shownPort = port === DEFAULT_PORTS[scheme] ? "" : `:${port}`;
  return { scheme, host, port, origin: `${scheme}://${host}${shownPort}` };
}

export function isIpAddress(host: string): boolean {
  return host.startsWith("[") || /^\d{1,3}(?:\.\d{1,3}){3}$/.test(host);
}

export function isLoopback(host: string): boolean {
  return host === "localhost" || host.endsWith(".localhost") || host === "[::1]" || /^127(?:\.\d{1,3}){3}$/.test(host);
}

function suffixLength(labels: string[]): number | null {
  for (const size of [3, 2]) if (labels.length >= size && HOSTED_SUFFIXES.has(labels.slice(-size).join("."))) return size;
  const top = labels[labels.length - 1];
  if (GENERIC_TLDS.has(top)) return 1;
  const second = labels[labels.length - 2];
  return COUNTRY_SECOND_LEVELS.get(top)?.includes(second) ? 2 : null;
}

export function registrableDomain(host: string): string | null {
  if (isIpAddress(host) || isLoopback(host)) return null;
  const labels = host.split(".");
  if (labels.length < 2 || labels.some((label) => !label)) return null;
  const size = suffixLength(labels);
  if (size === null || labels.length <= size) return null;
  return labels.slice(-(size + 1)).join(".");
}

export function fillable(page: ParsedOrigin): boolean {
  return page.scheme === "https" || isLoopback(page.host);
}

function withoutWww(host: string): string {
  return host.startsWith("www.") ? host.slice(4) : host;
}

function portsAgree(saved: ParsedOrigin, page: ParsedOrigin): boolean {
  if (saved.scheme === page.scheme) return saved.port === page.port;
  return saved.scheme === "http" && page.scheme === "https" && saved.port === 80 && page.port === 443;
}

export function matchTier(savedUrl: string, pageUrl: string, mode: MatchMode = "origin"): MatchTier | null {
  const saved = parseOrigin(savedUrl);
  const page = parseOrigin(pageUrl);
  if (!saved || !page || !fillable(page)) return null;
  if (saved.scheme === "https" && page.scheme !== "https") return null;
  if (!portsAgree(saved, page)) return null;
  if (saved.host === page.host) return saved.scheme === page.scheme ? "exact" : "host";
  if (!isIpAddress(saved.host) && withoutWww(saved.host) === withoutWww(page.host)) return "host";
  if (mode !== "site") return null;
  const savedSite = registrableDomain(saved.host);
  const pageSite = registrableDomain(page.host);
  return savedSite !== null && savedSite === pageSite ? "site" : null;
}

export type Matchable = { id: string; urls: string[]; match?: MatchMode; lastUsedAt?: number };

export type Ranked<T> = { item: T; tier: MatchTier };

export function rankMatches<T extends Matchable>(items: T[], pageUrl: string): Ranked<T>[] {
  const ranked: Ranked<T>[] = [];
  for (const item of items) {
    let best: MatchTier | null = null;
    for (const url of item.urls) {
      const tier = matchTier(url, pageUrl, item.match ?? "origin");
      if (tier && (!best || TIER_RANK[tier] > TIER_RANK[best])) best = tier;
    }
    if (best) ranked.push({ item, tier: best });
  }
  return ranked.sort((a, b) => TIER_RANK[b.tier] - TIER_RANK[a.tier] || (b.item.lastUsedAt ?? 0) - (a.item.lastUsedAt ?? 0));
}

export function sameOrigin(a: string, b: string): boolean {
  const left = parseOrigin(a);
  const right = parseOrigin(b);
  return left !== null && right !== null && left.origin === right.origin;
}
