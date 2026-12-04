import { loginsAdapter } from "./adapters.ts";
import { escapedBytes, fillableOrigin, isSeal, LOGIN_SAVE_LIFETIME_MS, LONGEST_USERNAME, MOST_PENDING_LOGINS } from "./logins.ts";
import { loaded, save, type CompanionState } from "./state.ts";
import { dataOwner, liveProfiles } from "./view.ts";

const ownerScope = (syncId: string) => `p:${syncId}`;
const refused = { saved: false, refused: true } as const;

export const queuedLogins = (c: CompanionState, scope: string) =>
  loginsAdapter({
    scope,
    saves: () => c.logins ?? [],
    drop: (s, keys) => {
      c.logins = (c.logins ?? []).filter((l) => l.scope !== s || !keys.has(l.key));
    },
  });

export function expireQueuedLogins(c: CompanionState, now: number) {
  c.logins = (c.logins ?? []).filter((l) => now - l.at < LOGIN_SAVE_LIFETIME_MS);
}

export function companionSaveLogin(input: { profile: string; owner: string; origin: string; username: string; sealed: string; at?: number }) {
  const c = loaded();
  const app = c.scopes.app;
  if (!liveProfiles(app).has(input.profile)) return refused;
  const { owner, origin, username, sealed } = input;
  if (typeof owner !== "string" || typeof origin !== "string" || typeof username !== "string" || typeof sealed !== "string") return refused;
  if (!fillableOrigin(origin) || escapedBytes(username) > LONGEST_USERNAME || !isSeal(sealed)) return refused;
  const scope = ownerScope(dataOwner(app, input.profile));
  if (scope !== ownerScope(owner)) return refused;
  const key = `pws:${origin}\n${username}`;
  const others = (c.logins ?? []).filter((l) => l.scope !== scope || l.key !== key);
  if (others.length >= MOST_PENDING_LOGINS) return refused;
  const previous = c.logins;
  const at = typeof input.at === "number" && Number.isFinite(input.at) ? input.at : Date.now();
  const seen = c.scopes[scope]?.records[key]?.h ?? null;
  c.logins = [...others, { scope, key, value: { o: origin, u: username, s: sealed }, seen, at }];
  let saved = false;
  try {
    saved = save(true);
  } finally {
    if (!saved) c.logins = previous;
  }
  return { saved };
}
