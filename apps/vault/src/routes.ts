import { Elysia, t } from "elysia";
import type { Auth } from "./auth.ts";
import { decoyKdf, parseKdf } from "./auth.ts";
import { DEFAULT_PAGE, InvalidChange, KINDS, MAX_BATCH, MAX_ENVELOPE_CHARS, MAX_PAGE, MAX_WRAPPED_KEY_CHARS, MIN_WRAPPED_KEY_CHARS, wrappedKeyProblem } from "./repository.ts";
import type { Change, VaultRepository } from "./repository.ts";
import { RateLimiter, json } from "./security.ts";

export type RouteDeps = { auth: Auth; repo: VaultRepository; secret: string; perUser: RateLimiter };

type Session = { user: { id: string; email: string }; session: { id: string; token: string } };

const Kind = t.Union(KINDS.map((kind) => t.Literal(kind)));
const ItemId = t.String({ pattern: "^[A-Za-z0-9_-]{16,64}$" });
const Data = t.String({ minLength: 40, maxLength: MAX_ENVELOPE_CHARS, pattern: "^[A-Za-z0-9_-]+$" });
const Version = t.Integer({ minimum: 0, maximum: 2_147_483_646 });
const ChangeBody = t.Object({ id: ItemId, kind: Kind, expectedVersion: Version, data: t.Union([Data, t.Null()]) }, { additionalProperties: false });

function conflict(conflicts: unknown[], missing: string[] = []): Response {
  return json(409, { error: "the vault changed on another device", current: conflicts[0] ?? null, conflicts, missing });
}

function invalid(error: unknown): Response {
  if (error instanceof InvalidChange) return json(400, { error: error.message });
  throw error;
}

export function vaultRoutes(deps: RouteDeps) {
  const { auth, repo } = deps;

  const signedIn = async (request: Request): Promise<Session | null> => {
    const found = await auth.api.getSession({ headers: request.headers });
    return (found as Session | null) ?? null;
  };

  return new Elysia({ prefix: "/api/v1", normalize: false })
    .get(
      "/prelogin",
      async ({ query }) => {
        const email = query.email.trim().toLowerCase();
        const kdf = parseKdf(await repo.kdfForEmail(email)) ?? decoyKdf(deps.secret, email);
        return { kdf };
      },
      { query: t.Object({ email: t.String({ minLength: 3, maxLength: 320 }) }) },
    )
    .group("/vault", (app) =>
      app
        .resolve(async ({ request }) => ({ session: await signedIn(request) }))
        .onBeforeHandle(({ session }) => {
          if (!session) return json(401, { error: "sign in first" });
          const allowed = deps.perUser.take(session.user.id);
          if (!allowed.ok) return json(429, { error: "too many requests" }, { "retry-after": String(allowed.retryAfter) });
        })
        .get("/key", async ({ session }) => {
          const user = session as Session;
          const key = await repo.getKey(user.user.id);
          if (!key) return json(404, { error: "this account has no vault key yet" });
          const kdf = parseKdf(await repo.kdfForEmail(user.user.email));
          return { ...key, kdf };
        })
        .put(
          "/key",
          async ({ session, body }) => {
            const user = session as Session;
            const problem = wrappedKeyProblem(body.wrappedKey);
            if (problem) return json(400, { error: problem });
            const written = await repo.putKey(user.user.id, body.expectedKeyVersion, body.wrappedKey);
            if (!written.ok) return json(409, { error: "the vault key changed on another device", current: written.current });
            return { keyVersion: written.keyVersion };
          },
          {
            body: t.Object(
              {
                expectedKeyVersion: Version,
                wrappedKey: t.String({ minLength: MIN_WRAPPED_KEY_CHARS, maxLength: MAX_WRAPPED_KEY_CHARS, pattern: "^[A-Za-z0-9_-]+$" }),
              },
              { additionalProperties: false },
            ),
          },
        )
        .get(
          "/items",
          async ({ session, query }) => {
            const user = session as Session;
            return repo.listItems(user.user.id, query.since ?? 0, query.limit ?? DEFAULT_PAGE);
          },
          {
            query: t.Object({
              since: t.Optional(t.Numeric({ minimum: 0, maximum: Number.MAX_SAFE_INTEGER })),
              limit: t.Optional(t.Numeric({ minimum: 1, maximum: MAX_PAGE })),
            }),
          },
        )
        .put(
          "/items/:id",
          async ({ session, params, body }) => {
            const user = session as Session;
            try {
              const result = await repo.applyChanges(user.user.id, [{ id: params.id, kind: body.kind, expectedVersion: body.expectedVersion, data: body.data }]);
              if (!result.ok) return conflict(result.conflicts, result.missing);
              return { item: result.applied[0] };
            } catch (error) {
              return invalid(error);
            }
          },
          {
            params: t.Object({ id: ItemId }),
            body: t.Object({ kind: Kind, expectedVersion: Version, data: Data }, { additionalProperties: false }),
          },
        )
        .delete(
          "/items/:id",
          async ({ session, params, query }) => {
            const user = session as Session;
            try {
              const result = await repo.applyChanges(user.user.id, [{ id: params.id, kind: "login", expectedVersion: query.expectedVersion, data: null }]);
              if (!result.ok) return result.conflicts.length ? conflict(result.conflicts) : json(404, { error: "no such item" });
              return { item: result.applied[0] };
            } catch (error) {
              return invalid(error);
            }
          },
          { params: t.Object({ id: ItemId }), query: t.Object({ expectedVersion: t.Numeric({ minimum: 0, maximum: 2_147_483_646 }) }) },
        )
        .post(
          "/sync",
          async ({ session, body }) => {
            const user = session as Session;
            let applied: unknown[] = [];
            if (body.changes.length) {
              try {
                const result = await repo.applyChanges(user.user.id, body.changes as Change[]);
                if (!result.ok) return conflict(result.conflicts, result.missing);
                applied = result.applied;
              } catch (error) {
                return invalid(error);
              }
            }
            const page = await repo.listItems(user.user.id, body.since, MAX_PAGE);
            return { applied, ...page };
          },
          {
            body: t.Object(
              { since: t.Integer({ minimum: 0, maximum: Number.MAX_SAFE_INTEGER }), changes: t.Array(ChangeBody, { maxItems: MAX_BATCH }) },
              { additionalProperties: false },
            ),
          },
        )
        .get("/devices", async ({ session, request }) => {
          const user = session as Session;
          const sessions = (await auth.api.listSessions({ headers: request.headers })) as Record<string, unknown>[];
          const devices = sessions.map((found) => ({
            id: String(found.id),
            createdAt: new Date(found.createdAt as string).toISOString(),
            expiresAt: new Date(found.expiresAt as string).toISOString(),
            userAgent: typeof found.userAgent === "string" ? found.userAgent.slice(0, 200) : null,
            current: found.id === user.session.id,
          }));
          return { devices };
        })
        .delete(
          "/devices/:sessionId",
          async ({ session, request, params }) => {
            const user = session as Session;
            const sessions = (await auth.api.listSessions({ headers: request.headers })) as { id: string; token: string }[];
            const target = sessions.find((found) => found.id === params.sessionId);
            if (!target) return json(404, { error: "no such device" });
            await auth.api.revokeSession({ headers: request.headers, body: { token: target.token } });
            await repo.audit(user.user.id, "device.revoked", 0);
            return { revoked: true, current: target.id === user.session.id };
          },
          { params: t.Object({ sessionId: t.String({ minLength: 1, maxLength: 128 }) }) },
        ),
    );
}
