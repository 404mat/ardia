import { visible } from "../scope.ts";
import type { ScopeState } from "../scopeState.ts";

export type ViewLogin = { origin: string; username: string; sealed: string };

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
  if (/^\d+$/.test(labels[labels.length - 1]!) || /^0x/.test(labels[labels.length - 1]!)) return DOTTED_QUAD.test(host) && labels.every((label) => Number(label) <= 255);
  return true;
}

export function sealedLogins(scope: ScopeState | undefined): ViewLogin[] {
  if (!scope) return [];
  const out: ViewLogin[] = [];
  for (const [k, v] of visible(scope, "pws:")) {
    const { o, u, s } = (v && typeof v === "object" ? v : {}) as { o?: unknown; u?: unknown; s?: unknown };
    if (typeof o !== "string" || typeof u !== "string" || typeof s !== "string" || !s) continue;
    if (k !== `pws:${o}\n${u}` || !fillableOrigin(o)) continue;
    out.push({ origin: o, username: u, sealed: s });
  }
  return out.sort((a, z) => (a.origin < z.origin ? -1 : a.origin > z.origin ? 1 : a.username < z.username ? -1 : a.username > z.username ? 1 : 0));
}
