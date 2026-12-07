export type ParsedOrigin = { scheme: "http" | "https"; host: string; port: number; origin: string };

export type MatchMode = "origin" | "site";

export type MatchTier = "exact" | "host" | "site";

const TIER_RANK: Record<MatchTier, number> = { exact: 3, host: 2, site: 1 };

const MULTI_LABEL_SUFFIXES = new Set([
  "co.uk", "org.uk", "ac.uk", "gov.uk", "me.uk", "ltd.uk", "plc.uk", "net.uk", "sch.uk",
  "com.au", "net.au", "org.au", "edu.au", "gov.au", "id.au",
  "co.nz", "org.nz", "govt.nz", "ac.nz", "net.nz",
  "co.jp", "ne.jp", "or.jp", "ac.jp", "go.jp",
  "co.kr", "or.kr", "go.kr", "ac.kr",
  "com.br", "net.br", "org.br", "gov.br",
  "com.cn", "net.cn", "org.cn", "gov.cn", "edu.cn",
  "com.hk", "org.hk", "com.tw", "org.tw", "com.sg", "edu.sg", "gov.sg",
  "co.in", "net.in", "org.in", "gov.in", "ac.in",
  "co.za", "org.za", "gov.za", "com.mx", "org.mx", "gob.mx", "com.ar", "com.tr", "org.tr",
  "co.il", "org.il", "ac.il", "com.my", "com.ph", "com.vn", "co.id", "or.id", "co.th", "in.th",
  "github.io", "gitlab.io", "pages.dev", "workers.dev", "vercel.app", "netlify.app", "web.app",
  "firebaseapp.com", "herokuapp.com", "appspot.com", "blogspot.com", "azurewebsites.net",
  "cloudfront.net", "fly.dev", "onrender.com", "glitch.me", "repl.co", "s3.amazonaws.com",
]);

const GENERIC_SECOND_LEVELS = new Set(["ac", "co", "com", "edu", "go", "gob", "gov", "govt", "ltd", "mil", "ne", "net", "or", "org", "plc", "sch"]);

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

function looksLikeSuffix(labels: string[]): boolean {
  const top = labels[labels.length - 1];
  return /^[a-z]{2}$/.test(top) && GENERIC_SECOND_LEVELS.has(labels[labels.length - 2]);
}

export function registrableDomain(host: string): string | null {
  if (isIpAddress(host) || isLoopback(host)) return null;
  const labels = host.split(".");
  if (labels.length < 2 || labels.some((label) => !label)) return null;
  const lastTwo = labels.slice(-2).join(".");
  const lastThree = labels.slice(-3).join(".");
  if (MULTI_LABEL_SUFFIXES.has(lastThree)) return labels.length >= 4 ? labels.slice(-4).join(".") : null;
  if (MULTI_LABEL_SUFFIXES.has(lastTwo) || looksLikeSuffix(labels)) return labels.length >= 3 ? lastThree : null;
  return lastTwo;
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
