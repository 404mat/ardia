import { hostOf } from "@ardia/core";
import { engineProfile, isIncognitoProfile } from "../browser/model";
import type { BrowserState } from "../browser/store";
import type { HistoryEntry } from "../browser/types";
import { NO_HISTORY, suggestionHistoryOf } from "../history/history";
import { NO_TYPED_REDIRECTS, typedRedirectsForEngine, type TypedRedirect } from "./typedRedirectsStore";


const historyHostCache = new WeakMap<HistoryEntry[], string[]>();

export function historyHosts(history: HistoryEntry[]): string[] {
  let hosts = historyHostCache.get(history);
  if (!hosts) {
    const set = new Set<string>();
    for (const h of history) set.add(hostOf(h.url));
    set.delete("");
    historyHostCache.set(history, (hosts = [...set]));
  }
  return hosts;
}

let last: { tabs: BrowserState["tabs"]; history: HistoryEntry[]; redirects: TypedRedirect[]; profileId: string; hosts: string[] } | null = null;

export function knownHosts(s: BrowserState, profileId: string): string[] {
  const history = s.settings?.commandBarHistory === false ? NO_HISTORY : suggestionHistoryOf(s, profileId);
  const redirects = s.settings?.commandBarHistory === false || isIncognitoProfile(profileId) ? NO_TYPED_REDIRECTS : typedRedirectsForEngine(engineProfile(s, profileId));
  if (last && last.tabs === s.tabs && last.history === history && last.redirects === redirects && last.profileId === profileId) return last.hosts;
  const hosts: string[] = [];
  for (const t of Object.values(s.tabs)) if (t.profileId === profileId && t.url) hosts.push(hostOf(t.url));
  for (const r of redirects) {
    const h = hostOf(r.url);
    if (h) hosts.push(h);
  }
  const all = hosts.concat(historyHosts(history));
  last = { tabs: s.tabs, history, redirects, profileId, hosts: all };
  return all;
}
