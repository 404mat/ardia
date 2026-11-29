import { claimLaunchTab, clonePage, prepareTabTransfer, releaseTabTransfer, type PageEngine } from "../../platform/tabs";
import { isInternalTab } from "../pages/urls";
import { useBrowser, type BrowserState } from "../browser/store";
import { changedIds } from "../browser/changes";
import { earlyLaunchTabOn, launchTab } from "./launchTab";
import { engineProfile } from "../browser/model";
import { adoptOf, hasPage, navigationOf } from "./pageSession";
import { adoptKind } from "./adoptIds";
import { consentToken } from "../telemetry/client";
import { noteDuplicateTabClone } from "../telemetry/tidyTabsCounts";
import { tabEngine } from "../engines/engines";
import type { Tab } from "../browser/types";
import { webviews } from "../../platform/webviews";
import { issuedSeq } from "./earlyNavigate";
import { focusedWindowOf } from "../windows/ui";

export const wantsPage = (t: Tab | undefined): t is Tab => !!t && hasPage(t) && !isInternalTab(t);

const handedOff = new Map<string, string>();

type Handoff = { seq: number | undefined; engine: PageEngine };
const handoffs = new Map<string, Handoff>();

export function takeHandOff(tabId: string, engine: PageEngine): Handoff | null {
  const handoff = handoffs.get(tabId);
  if (!handoff || !handedOff.has(tabId)) return null;
  handoffs.delete(tabId);
  handedOff.delete(tabId);
  if (handoff.engine === engine) return handoff;
  releaseTabTransfer(tabId);
  return null;
}

export function handOff(tabId: string, profile: string, engine: PageEngine) {
  handedOff.set(tabId, profile);
  handoffs.set(tabId, { seq: issuedSeq(tabId), engine });
  prepareTabTransfer(tabId);
}

const clonedCopies = new Map<string, string>();

function cloneWhenDuplicated(s: BrowserState, copy: Tab) {
  const source = adoptKind(adoptOf(copy));
  if (source?.kind !== "clone" || tabEngine(s, copy.id) !== "chromium") return;
  const consent = consentToken();
  void clonePage(source.key, copy.id).then(
    (cloned) => {
      if (cloned === null) return;
      noteDuplicateTabClone(cloned, consent);
      if (!cloned) return;
      clonedCopies.set(copy.id, copy.profileId);
      settleClonedCopy(copy.id, useBrowser.getState().tabs[copy.id]);
    },
    () => {},
  );
}

function settleClonedCopy(id: string, tab: Tab | undefined) {
  const profileId = clonedCopies.get(id);
  if (profileId === undefined || (wantsPage(tab) && tab.profileId === profileId)) return;
  clonedCopies.delete(id);
  releaseTabTransfer(id);
}

export function startTabPages() {
  claimLaunch();
  useBrowser.subscribeTo(["tabs"], (s, prev) => {
    if (s.tabs === prev.tabs) return;
    for (const id of changedIds(s.tabs, prev.tabs)) {
      const tab = s.tabs[id];
      const before = prev.tabs[id];
      const profile = tab && engineProfile(s, tab.profileId);
      if (tab && !before) cloneWhenDuplicated(s, tab);
      else settleClonedCopy(id, tab);
      if (tab && before && tab.windowId !== before.windowId && webviews.has(id) && profile === engineProfile(s, before.profileId)) handOff(id, profile!, tabEngine(s, id));
      const kept = handedOff.get(id);
      if (kept !== undefined && !(wantsPage(tab) && profile === kept)) {
        handedOff.delete(id);
        handoffs.delete(id);
        releaseTabTransfer(id);
      }
    }
  });
}

function claimLaunch() {
  const s = useBrowser.getState();
  const launch = earlyLaunchTabOn() ? launchTab(s, focusedWindowOf(s)) : null;
  const tab = launch ? s.tabs[launch.id] : undefined;
  const kept = launch && wantsPage(tab) && navigationOf(tab)?.url === launch.url && tabEngine(s, launch.id) === "chromium" ? launch : null;
  if (kept) {
    handedOff.set(kept.id, kept.profile);
    handoffs.set(kept.id, { seq: navigationOf(tab)?.seq, engine: "chromium" });
  }
  claimLaunchTab(kept?.id ?? "", kept?.url ?? "", kept?.profile ?? "");
}
