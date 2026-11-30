import { appUrlRoute, resolveInput } from "@ardia/core";

const INTERNAL = /^(view-source:)?chrome:\/\/([^/?#]*)/i;
const ENGINE_URL = /^(?:view-source:)?chrome:\/\//i;
const ENGINE_SETTINGS = /^(?:view-source:)?chrome:\/\/settings(?:[/?#]|$)/i;
const PLAIN_HOST = /^[a-z0-9-]{1,32}$/;

export type AddressTarget = "engine" | "app" | "search";

export function addressTarget(url: string): AddressTarget {
  if (ENGINE_URL.test(url)) return "engine";
  const route = appUrlRoute(url.replace(/^view-source:/i, ""));
  if (!route) return "search";
  return route.kind === "engine" ? "engine" : "app";
}

function noteInternalAddress(typed: string, url: string) {
  const internal = INTERNAL.exec(typed);
  if (!internal) return;
  const host = internal[2]!.toLowerCase();
  console.info(`[address] internal scheme=${internal[1] ? "view-source:chrome" : "chrome"} host=${PLAIN_HOST.test(host) ? host : "other"} target=${addressTarget(url)}`);
}

export function resolveAddress(typed: string, searchPrefix: () => string): string {
  const url = ENGINE_SETTINGS.test(typed) ? typed : resolveInput(typed, searchPrefix());
  noteInternalAddress(typed, url);
  return url;
}
