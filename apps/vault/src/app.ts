import { Elysia } from "elysia";
import type { Auth } from "./auth.ts";
import type { VaultRepository } from "./repository.ts";
import { vaultRoutes } from "./routes.ts";
import { DEFAULT_CLIENT_IP_HEADER, RateLimiter, bounded, clientIp, corsHeaders, forwardedHeaders, json, secured } from "./security.ts";

export type AppOptions = {
  auth: Auth;
  repo: VaultRepository;
  secret: string;
  baseURL: string;
  allowedOrigins: string[];
  clientIpHeader?: string;
  perUserPerMinute?: number;
  perIpPerMinute?: number;
  requireEmailVerification?: boolean;
  now?: () => number;
};

export type VaultApp = { fetch: (request: Request) => Promise<Response>; app: { handle: (request: Request) => Promise<Response> } };

export function createApp(options: AppOptions): VaultApp {
  const now = options.now ?? Date.now;
  const perUser = new RateLimiter(options.perUserPerMinute ?? 300, 60_000, now);
  const perIp = new RateLimiter(options.perIpPerMinute ?? 600, 60_000, now);
  const allowed = new Set(options.allowedOrigins);
  const https = options.baseURL.startsWith("https://");
  const ipHeader = options.clientIpHeader ?? DEFAULT_CLIENT_IP_HEADER;

  const app = new Elysia({ normalize: false })
    .onError(({ code }) => {
      if (code === "VALIDATION" || code === "PARSE") return json(400, { error: "the request isn't valid" });
      if (code === "NOT_FOUND") return json(404, { error: "not found" });
      return json(500, { error: "the vault server hit a problem" });
    })
    .get("/healthz", async () => {
      const db = await options.repo.ping();
      return db ? { ok: true, db: true } : json(503, { ok: false, db: false });
    })
    .mount(options.auth.handler)
    .use(vaultRoutes({ auth: options.auth, repo: options.repo, secret: options.secret, perUser, requireEmailVerification: options.requireEmailVerification ?? false }));

  const fetch = async (request: Request): Promise<Response> => {
    const cors = corsHeaders(request.headers.get("origin"), allowed);
    if (request.method === "OPTIONS") return secured(new Response(null, { status: cors ? 204 : 403 }), cors, https);
    const ip = clientIp(request, ipHeader);
    const limited = perIp.take(ip ?? "unknown");
    if (!limited.ok) return secured(json(429, { error: "too many requests" }, { "retry-after": String(limited.retryAfter) }), cors, https);
    const checked = await bounded(request, forwardedHeaders(request.headers, ip));
    if (!checked) return secured(json(413, { error: "the request is too large" }), cors, https);
    let response: Response;
    try {
      response = await app.handle(checked);
    } catch {
      response = json(500, { error: "the vault server hit a problem" });
    }
    return secured(response, cors, https);
  };

  return { fetch, app: app as unknown as VaultApp["app"] };
}
