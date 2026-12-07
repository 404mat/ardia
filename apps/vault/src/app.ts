import { Elysia } from "elysia";
import type { ServerRequest } from "srvx";
import type { Auth } from "./auth.ts";
import type { VaultRepository } from "./repository.ts";
import { vaultRoutes } from "./routes.ts";
import { RateLimiter, bounded, clientIp, corsHeaders, forwardedHeaders, json, secured } from "./security.ts";

const HEALTH_PATH = "/healthz";
const HEALTH_CACHE_MS = 2_000;
const AUTH_PREFIX = "/api/auth/";
const RESEND_PATH = "/api/auth/send-verification-email";
export const RESENDS_PER_WINDOW = 3;
export const RESEND_WINDOW_MS = 10 * 60_000;

export const AUTH_ROUTES = new Set([
  "POST /api/auth/sign-up/email",
  "POST /api/auth/sign-in/email",
  "POST /api/auth/sign-out",
  "GET /api/auth/verify-email",
  `POST ${RESEND_PATH}`,
]);

export function authRouteAllowed(method: string, pathname: string): boolean {
  return AUTH_ROUTES.has(`${method.toUpperCase()} ${pathname}`);
}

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

export function createApp(options: AppOptions) {
  const now = options.now ?? Date.now;
  const perUser = new RateLimiter(options.perUserPerMinute ?? 300, 60_000, now);
  const perIp = new RateLimiter(options.perIpPerMinute ?? 600, 60_000, now);
  const resends = new RateLimiter(RESENDS_PER_WINDOW, RESEND_WINDOW_MS, now);
  const allowed = new Set(options.allowedOrigins);
  const https = options.baseURL.startsWith("https://");
  let healthCache: { ok: boolean; expiresAt: number } | null = null;
  let healthPending: Promise<boolean> | null = null;

  const checkHealth = (): Promise<boolean> => {
    if (healthCache && now() < healthCache.expiresAt) return Promise.resolve(healthCache.ok);
    if (!healthPending) {
      healthPending = options.repo
        .ping()
        .catch(() => false)
        .then((ok) => {
          healthCache = { ok, expiresAt: now() + HEALTH_CACHE_MS };
          return ok;
        })
        .finally(() => {
          healthPending = null;
        });
    }
    return healthPending;
  };

  const app = new Elysia({ normalize: false })
    .onError(({ code }) => {
      if (code === "VALIDATION" || code === "PARSE") return json(400, { error: "the request isn't valid" });
      if (code === "NOT_FOUND") return json(404, { error: "not found" });
      return json(500, { error: "the vault server hit a problem" });
    })
    .get(HEALTH_PATH, async () => {
      const db = await checkHealth();
      return db ? { ok: true, db: true } : json(503, { ok: false, db: false });
    })
    .use(vaultRoutes({ auth: options.auth, repo: options.repo, secret: options.secret, perUser, requireEmailVerification: options.requireEmailVerification ?? false }));

  const fetch = async (request: ServerRequest): Promise<Response> => {
    const cors = corsHeaders(request.headers.get("origin"), allowed);
    if (request.method === "OPTIONS") return secured(new Response(null, { status: cors ? 204 : 403 }), cors, https);
    const ip = clientIp(request, options.clientIpHeader);
    const pathname = new URL(request.url).pathname;
    const limited = pathname === HEALTH_PATH ? null : perIp.take(ip ?? "unknown");
    if (limited && !limited.ok) return secured(json(429, { error: "too many requests" }, { "retry-after": String(limited.retryAfter) }), cors, https);
    const isAuth = pathname.startsWith(AUTH_PREFIX);
    if (isAuth && !authRouteAllowed(request.method, pathname)) return secured(json(404, { error: "not found" }), cors, https);
    const resend = isAuth && pathname === RESEND_PATH ? resends.take(ip ?? "unknown") : null;
    if (resend && !resend.ok) return secured(json(429, { error: "too many requests" }, { "retry-after": String(resend.retryAfter) }), cors, https);
    const checked = await bounded(request, forwardedHeaders(request.headers, ip));
    if (!checked) return secured(json(413, { error: "the request is too large" }), cors, https);
    let response: Response;
    try {
      response = isAuth ? await options.auth.handler(checked) : await app.handle(checked);
    } catch {
      response = json(500, { error: "the vault server hit a problem" });
    }
    return secured(response, cors, https);
  };

  return { fetch, app };
}

export type VaultApp = ReturnType<typeof createApp>;
