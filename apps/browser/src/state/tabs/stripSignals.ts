import { hostOf } from "@ardia/core";
import { useEffect, useMemo, useSyncExternalStore } from "react";
import { create } from "zustand";
import { useBrowser, type BrowserState } from "../browser/store";
import { tabTitle, viewTabIds } from "../browser/model";
import { sameSiteTitles } from "./sameSiteTitles";
import { sleepsNow } from "./openers";
import { onLiveChange } from "./tabLive";
import { useLifecycle } from "./sleepingTabs";
import { playingIn, stripModeOf, type StripMode } from "./stripMode";
import { chosenHere } from "../settings/retiredDefaults";

const NONE: readonly string[] = [];
const split = (signature: string) => (signature ? signature.split("\n") : NONE);

export const useStripMode = (windowId: string): StripMode => useBrowser((s) => stripModeOf(s, windowId));

const plainTabs = (s: BrowserState, windowId: string, profileId: string) => viewTabIds(s, windowId, profileId).filter((id) => s.tabs[id] && !s.tabs[id]!.pin);

export function sleepersByIdle(s: BrowserState, windowId: string, profileId: string): string[] {
  return plainTabs(s, windowId, profileId)
    .filter((id) => sleepsNow(s, id))
    .sort((a, b) => s.tabs[a]!.lastActiveAt - s.tabs[b]!.lastActiveAt);
}

export function useStripSleepers(enabled: boolean, windowId: string, profileId: string): readonly string[] {
  useLifecycle((l) => (enabled ? l.discarded : null));
  const signature = useBrowser((s) => (enabled ? sleepersByIdle(s, windowId, profileId).join("\n") : ""));
  return useMemo(() => split(signature), [signature]);
}

const subscribePlaying = (listener: () => void) => onLiveChange((_id, next, prev) => void (next.playingAudio !== prev.playingAudio && listener()));
const inert = () => () => {};

export function useStripPlaying(enabled: boolean, windowId: string, profileId: string): ReadonlySet<string> {
  const read = () => (enabled ? playingIn(useBrowser.getState(), windowId, profileId).join("\n") : "");
  const live = useSyncExternalStore(enabled ? subscribePlaying : inert, read, read);
  const order = useBrowser((s) => (enabled ? s.windows[windowId]?.tabIds : undefined));
  const signature = useMemo(read, [live, order, enabled]);
  return useMemo(() => new Set(split(signature)), [signature]);
}

export function useStripListPlaying(windowId: string): ReadonlySet<string> {
  const genius = useBrowser((s) => stripModeOf(s, windowId) === "genius");
  const profileId = useBrowser((s) => s.windows[windowId]?.profileId ?? "");
  return useStripPlaying(genius, windowId, profileId);
}

const titleMemo = new Map<string, { tabs: BrowserState["tabs"]; order: string[] | undefined; inputs: string; signature: string }>();

function shortTitleSignature(s: BrowserState, windowId: string, profileId: string): string {
  const key = `${windowId}|${profileId}`;
  const order = s.windows[windowId]?.tabIds;
  const cached = titleMemo.get(key);
  if (cached && cached.tabs === s.tabs && cached.order === order) return cached.signature;
  const tabs = plainTabs(s, windowId, profileId).flatMap((id) => {
    const t = s.tabs[id]!;
    return t.customTitle ? [] : [{ id, title: tabTitle(t), site: hostOf(t.url) }];
  });
  const inputs = tabs.map((t) => `${t.id}\t${t.site}\t${t.title}`).join("\n");
  const signature = cached?.inputs === inputs ? cached.signature : [...sameSiteTitles(tabs)].map(([id, short]) => `${id}\t${short}`).join("\n");
  titleMemo.set(key, { tabs: s.tabs, order, inputs, signature });
  if (titleMemo.size > 16) for (const k of titleMemo.keys()) if (!s.windows[k.split("|")[0]!]) titleMemo.delete(k);
  return signature;
}

type ShortTitles = { byStrip: Record<string, Record<string, string>> };
const useShortTitles = create<ShortTitles>()(() => ({ byStrip: {} }));

export function useSameSiteTitles(enabled: boolean, windowId: string, profileId: string) {
  const signature = useBrowser((s) => (enabled ? shortTitleSignature(s, windowId, profileId) : ""));
  const key = `${windowId}|${profileId}`;
  useEffect(() => {
    const titles = Object.fromEntries(split(signature).map((line) => line.split("\t") as [string, string]));
    useShortTitles.setState((st) => (!signature && !st.byStrip[key] ? st : { byStrip: { ...st.byStrip, [key]: titles } }));
  }, [signature, key]);
}

export const useStripShortTitle = (windowId: string, profileId: string, tabId: string): string | undefined =>
  useShortTitles((st) => st.byStrip[`${windowId}|${profileId}`]?.[tabId]);

export const useNewTabsBesideByGenius = (top: boolean) => useBrowser((s) => top && s.settings.tabStripMode === "genius" && !chosenHere(s.settingsMeta, "newTabPosition"));
