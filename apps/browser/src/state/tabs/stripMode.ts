import type { BrowserState } from "../browser/store";
import { tabLayoutOf, viewTabIds } from "../browser/model";
import { shownLiveOf } from "./tabLive";
import { chosenHere } from "../settings/retiredDefaults";
import { DEFAULT_SETTINGS, type Settings } from "../settings/settings";

export type StripMode = Settings["tabStripMode"];

export const stripModeOf = (s: BrowserState, windowId: string): StripMode =>
  tabLayoutOf(s, windowId) === "top" ? s.settings.tabStripMode : "classic";

export const geniusStrip = (s: BrowserState, windowId: string) => stripModeOf(s, windowId) === "genius";

export const chosenSomewhere = (s: Pick<BrowserState, "settings" | "settingsMeta">, key: "newTabPosition" | "afterClosingTab") =>
  chosenHere(s.settingsMeta, key) || s.settings[key] !== DEFAULT_SETTINGS[key];

export function newTabPositionIn(s: BrowserState, windowId: string): Settings["newTabPosition"] {
  if (!geniusStrip(s, windowId) || chosenSomewhere(s, "newTabPosition")) return s.settings.newTabPosition;
  return "nextToCurrent";
}

export function returnsToSource(s: BrowserState, windowId: string): boolean {
  if (!geniusStrip(s, windowId)) return false;
  return s.settings.afterClosingTab === "previouslyActive" || !chosenSomewhere(s, "afterClosingTab");
}

export const playingIn = (s: BrowserState, windowId: string, profileId: string): string[] =>
  viewTabIds(s, windowId, profileId).filter((id) => s.tabs[id] && !s.tabs[id]!.pin && shownLiveOf(s, id).playingAudio);
