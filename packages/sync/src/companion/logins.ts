import { visible } from "../scope.ts";
import type { ScopeState } from "../scopeState.ts";

export type ViewLogin = { origin: string; username: string; sealed: string };
export type ViewLoginOwner = { owner: string; logins: ViewLogin[] };
export type ViewLogins = { owners: ViewLoginOwner[]; truncated: boolean };

export const LONGEST_SEALED = 8192;
export const MOST_LOGINS = 5000;
export const MOST_SEALED_BYTES = 4 * 1024 * 1024;

const HOST_LABEL = /^[a-z0-9_](?:[a-z0-9_-]{0,61}[a-z0-9_])?$/;
const DOTTED_QUAD = /^(?:0|[1-9]\d{0,2})(?:\.(?:0|[1-9]\d{0,2})){3}$/;
const HTTPS_ORIGIN = /^https:\/\/([^/:@\s]{1,253})(?::([1-9]\d{0,4}))?$/;

export function fillableOrigin(origin: string): boolean {
  const match = HTTPS_ORIGIN.exec(origin);
  if (!match) return false;
  const [, host, port] = match as unknown as [string, string, string | undefined];
  if (port !== undefined && (Number(port) > 65535 || port === "443")) return false;
  const labels = (host.endsWith(".") ? host.slice(0, -1) : host).split(".");
  if (!labels.every((label) => HOST_LABEL.test(label))) return false;
  if (/^\d+$/.test(labels[labels.length - 1]!) || /^0x[0-9a-f]*$/.test(labels[labels.length - 1]!)) return DOTTED_QUAD.test(host) && labels.every((label) => Number(label) <= 255);
  return true;
}

const byKey = (a: ViewLogin, z: ViewLogin) => (a.origin < z.origin ? -1 : a.origin > z.origin ? 1 : a.username < z.username ? -1 : a.username > z.username ? 1 : 0);

function ownerLogins(scope: ScopeState | undefined): ViewLogin[] {
  const sealed: ViewLogin[] = [];
  for (const [k, v] of scope ? visible(scope, "pws:") : []) {
    const { o, u, s } = (v && typeof v === "object" ? v : {}) as { o?: unknown; u?: unknown; s?: unknown };
    if (typeof o !== "string" || typeof u !== "string" || typeof s !== "string" || !s || s.length > LONGEST_SEALED) continue;
    if (k !== `pws:${o}\n${u}` || !fillableOrigin(o)) continue;
    sealed.push({ origin: o, username: u, sealed: s });
  }
  return sealed.sort(byKey);
}

export function viewLogins(owners: string[], scopes: Record<string, ScopeState>): ViewLogins {
  let count = 0;
  let bytes = 0;
  let truncated = false;
  const listed = [...new Set(owners)].sort().map((owner) => {
    const logins: ViewLogin[] = [];
    for (const login of ownerLogins(scopes[`p:${owner}`])) {
      if (count >= MOST_LOGINS || bytes + login.sealed.length > MOST_SEALED_BYTES) {
        truncated = true;
        continue;
      }
      count += 1;
      bytes += login.sealed.length;
      logins.push(login);
    }
    return { owner, logins };
  });
  return { owners: listed, truncated };
}
