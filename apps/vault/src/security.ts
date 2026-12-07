export const MAX_BODY_BYTES = 2 * 1024 * 1024;

export const SECURITY_HEADERS: Record<string, string> = {
  "cache-control": "no-store",
  pragma: "no-cache",
  "x-content-type-options": "nosniff",
  "x-frame-options": "DENY",
  "referrer-policy": "no-referrer",
  "content-security-policy": "default-src 'none'; frame-ancestors 'none'",
  "cross-origin-resource-policy": "same-origin",
  "permissions-policy": "interest-cohort=()",
};

export class RateLimiter {
  limit: number;
  windowMs: number;
  now: () => number;
  hits = new Map<string, { start: number; count: number }>();

  constructor(limit: number, windowMs: number, now: () => number = Date.now) {
    this.limit = limit;
    this.windowMs = windowMs;
    this.now = now;
  }

  take(key: string): { ok: boolean; retryAfter: number } {
    const now = this.now();
    if (this.hits.size > 50_000) {
      for (const [known, entry] of this.hits) if (now - entry.start >= this.windowMs) this.hits.delete(known);
    }
    const entry = this.hits.get(key);
    if (!entry || now - entry.start >= this.windowMs) {
      this.hits.set(key, { start: now, count: 1 });
      return { ok: true, retryAfter: 0 };
    }
    entry.count += 1;
    if (entry.count <= this.limit) return { ok: true, retryAfter: 0 };
    return { ok: false, retryAfter: Math.ceil((entry.start + this.windowMs - now) / 1000) };
  }
}

export function clientIp(request: Request): string {
  const forwarded = request.headers.get("x-forwarded-for");
  const first = forwarded?.split(",")[0]?.trim();
  return first && first.length <= 64 ? first : "unknown";
}

export function json(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json", ...headers } });
}

export function corsHeaders(origin: string | null, allowed: Set<string>): Record<string, string> | null {
  if (!origin || !allowed.has(origin)) return null;
  return {
    "access-control-allow-origin": origin,
    "access-control-allow-credentials": "true",
    "access-control-allow-headers": "authorization, content-type",
    "access-control-allow-methods": "GET, POST, PUT, DELETE, OPTIONS",
    "access-control-expose-headers": "set-auth-token",
    "access-control-max-age": "600",
    vary: "Origin",
  };
}

export function secured(response: Response, extra: Record<string, string> | null, https: boolean): Response {
  const headers = new Headers(response.headers);
  for (const [name, value] of Object.entries(SECURITY_HEADERS)) headers.set(name, value);
  if (https) headers.set("strict-transport-security", "max-age=63072000; includeSubDomains");
  headers.delete("access-control-allow-origin");
  headers.delete("access-control-allow-credentials");
  if (extra) for (const [name, value] of Object.entries(extra)) headers.set(name, value);
  headers.delete("x-powered-by");
  return new Response(response.body, { status: response.status, statusText: response.statusText, headers });
}

export async function bounded(request: Request, max = MAX_BODY_BYTES): Promise<Request | null> {
  if (request.method === "GET" || request.method === "HEAD" || !request.body) return request;
  const declared = Number(request.headers.get("content-length") ?? "NaN");
  if (Number.isFinite(declared) && declared > max) return null;
  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > max) {
      await reader.cancel();
      return null;
    }
    chunks.push(value);
  }
  const body = new Uint8Array(size);
  let at = 0;
  for (const chunk of chunks) {
    body.set(chunk, at);
    at += chunk.byteLength;
  }
  return new Request(request.url, { method: request.method, headers: request.headers, body });
}
