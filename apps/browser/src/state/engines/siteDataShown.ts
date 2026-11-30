import { useBrowser, type BrowserState } from "../browser/store";
import { engineProfile, isIncognitoProfile } from "../browser/model";
import { hasPage } from "../tabs/pageSession";
import { tabEngine } from "./engines";
import { coveredBy, domainOfKey, knowsRegistrableDomain, registrableDomain, siteOfOrigin, webOrigin } from "./siteDataMerge";

const LEFT_WEBKIT_GRACE_MS = 5_000;

type Shown = { profile: string; site: string };

const shownInWebKit = new Map<string, Shown>();
const leftWebKit = new Map<string, number>();
const loadingIntoWebKit = new Map<string, number>();

function leave(shown: Shown) {
  const now = Date.now();
  for (const [key, at] of leftWebKit) if (now - at >= LEFT_WEBKIT_GRACE_MS) leftWebKit.delete(key);
  leftWebKit.set(`${shown.profile}|${shown.site}`, now);
}

export function noteWebKitShown(tabId: string, url: string) {
  const s = useBrowser.getState();
  const t = s.tabs[tabId];
  const origin = t && !isIncognitoProfile(t.profileId) ? webOrigin(url) : null;
  const site = origin ? siteOfOrigin(origin) : null;
  const profile = t ? engineProfile(s, t.profileId) : "";
  const was = shownInWebKit.get(tabId);
  if (was && was.site === site && was.profile === profile) return;
  if (was) leave(was);
  if (site) shownInWebKit.set(tabId, { profile, site });
  else shownInWebKit.delete(tabId);
}

const stillShown = (s: BrowserState, tabId: string, profile: string) => {
  const t = s.tabs[tabId];
  return !!t && tabEngine(s, tabId) === "webkit" && hasPage(t) && engineProfile(s, t.profileId) === profile;
};

export function forgetHiddenWebKitTabs(s: BrowserState) {
  for (const [tabId, shown] of shownInWebKit)
    if (!stillShown(s, tabId, shown.profile)) {
      shownInWebKit.delete(tabId);
      leave(shown);
    }
}

export function shownNow(profile: string, site: string): boolean {
  const s = useBrowser.getState();
  for (const [tabId, shown] of shownInWebKit) if (shown.profile === profile && shown.site === site && stillShown(s, tabId, profile)) return true;
  return false;
}

export function beforeWebKitPage<T>(profile: string, site: string, carry: Promise<T>): Promise<T> {
  const key = `${profile}|${site}`;
  loadingIntoWebKit.set(key, (loadingIntoWebKit.get(key) ?? 0) + 1);
  return carry.finally(() => {
    const left = (loadingIntoWebKit.get(key) ?? 1) - 1;
    if (left > 0) loadingIntoWebKit.set(key, left);
    else loadingIntoWebKit.delete(key);
  });
}

function sitesInWebKit(profile: string): string[] {
  const s = useBrowser.getState();
  const now = Date.now();
  const sites = new Set<string>();
  for (const [tabId, shown] of shownInWebKit) if (shown.profile === profile && stillShown(s, tabId, profile)) sites.add(shown.site);
  for (const [key, at] of leftWebKit) if (now - at < LEFT_WEBKIT_GRACE_MS && key.startsWith(`${profile}|`)) sites.add(key.slice(profile.length + 1));
  return [...sites].filter((site) => !loadingIntoWebKit.has(`${profile}|${site}`));
}

export const webKitShows = (profile: string, site: string) => sitesInWebKit(profile).includes(site);

const cookieReaches = (cookieDomain: string, site: string) => coveredBy(cookieDomain, [site]) || (cookieDomain.startsWith(".") && coveredBy(site, [cookieDomain.replace(/^\.+/, "").toLowerCase()]));

export function webKitDropsCount(profile: string): (key: string) => boolean {
  const sites = sitesInWebKit(profile);
  return (key) => {
    const domain = domainOfKey(key);
    return knowsRegistrableDomain(domain) ? sites.includes(registrableDomain(domain)) : sites.some((site) => cookieReaches(domain, site));
  };
}

export function resetShownForTest() {
  shownInWebKit.clear();
  leftWebKit.clear();
  loadingIntoWebKit.clear();
}
