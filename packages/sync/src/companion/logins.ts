import { visible } from "../scope.ts";
import type { ScopeState } from "../scopeState.ts";

export type ViewLogin = { origin: string; username: string; sealed: string };
export type ViewLoginKey = { origin: string; username: string };
export type ViewLoginOwner = { owner: string; complete: boolean; present: ViewLoginKey[]; logins: ViewLogin[] };

export const LONGEST_SEALED = 8192;
export const MOST_ELIGIBLE_LOGINS = 5000;
export const MOST_PRESENT_LOGINS = 20000;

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

const byKey = (a: ViewLoginKey, z: ViewLoginKey) => (a.origin < z.origin ? -1 : a.origin > z.origin ? 1 : a.username < z.username ? -1 : a.username > z.username ? 1 : 0);

export function ownerLogins(owner: string, scope: ScopeState | undefined): ViewLoginOwner {
  const present: ViewLoginKey[] = [];
  const sealed: ViewLogin[] = [];
  let complete = true;
  for (const [k, v] of scope ? visible(scope, "pws:") : []) {
    const { o, u, s } = (v && typeof v === "object" ? v : {}) as { o?: unknown; u?: unknown; s?: unknown };
    if (typeof o !== "string" || typeof u !== "string") continue;
    if (k !== `pws:${o}\n${u}` || !fillableOrigin(o)) continue;
    if (present.length >= MOST_PRESENT_LOGINS) complete = false;
    else present.push({ origin: o, username: u });
    if (typeof s === "string" && s && s.length <= LONGEST_SEALED) sealed.push({ origin: o, username: u, sealed: s });
  }
  return { owner, complete, present: complete ? present.sort(byKey) : [], logins: sealed.sort(byKey).slice(0, MOST_ELIGIBLE_LOGINS) };
}
