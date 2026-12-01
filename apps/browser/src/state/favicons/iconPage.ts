import { faviconOutlived, noteFavicon } from "./favicons";
import { useBrowser } from "../browser/store";
import { iconPageOf, setIconPage } from "../tabs/pageState";
import { updateTab } from "../tabs/actions";
import { noteUnreadFavicon } from "../tabs/unread";
import { noteTypedRedirectFavicon } from "../omnibox/typedRedirects";

export function adoptIconPage(tabId: string) {
  if (iconPageOf(tabId) === null) setIconPage(tabId, useBrowser.getState().tabs[tabId]?.url || null);
}

export function noteIconPage(tabId: string) {
  setIconPage(tabId, useBrowser.getState().tabs[tabId]?.url || null);
}

export function dropOutlivedFavicon(tabId: string, url: string, isLoading: boolean) {
  const tab = useBrowser.getState().tabs[tabId];
  if (!isLoading && tab?.favicon && faviconOutlived(iconPageOf(tabId), url)) useBrowser.getState().updateTab(tabId, { favicon: null });
}

export function showPageFavicon(tabId: string, favicon: string) {
  if (!favicon || !useBrowser.getState().tabs[tabId]) return;
  noteIconPage(tabId);
  updateTab(tabId, { favicon });
  noteFavicon(tabId, favicon);
  noteTypedRedirectFavicon(tabId, favicon);
  noteUnreadFavicon(tabId, useBrowser.getState().tabs[tabId]?.url ?? "", favicon);
}
