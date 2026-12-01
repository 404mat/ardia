import type { StripTrigger, TabStripCommand } from "../../platform/tabs";
import type { BrowserState } from "../browser/store";
import { useMedia } from "../media/media";
import { consentToken, counted, queueLog, type ConsentToken } from "../telemetry/client";
import { switchingPress } from "./tabReveal";

export const BOUNCE_WINDOW_MS = 2000;
const TRIGGERS = ["activate", "insert", "remove", "attach", "observer", "closed", "unknown"] as const satisfies readonly (StripTrigger | "unknown")[];

type Switch = { from: string; to: string; at: number; nativePress: boolean; consent: ConsentToken | null; acked: boolean; judged: boolean };

export type StripNote = {
  trigger: StripTrigger | "unknown";
  deferred: boolean;
  deferredInferred: boolean;
  deferredFor: "lastAck" | "inflight" | "older" | "none";
  activeFallback: boolean;
  sinceAckMs: number;
  inflight: TabStripCommand["op"] | "none";
  pendingActive: boolean;
  siblings: boolean;
};

const UNKNOWN_NOTE: StripNote = {
  trigger: "unknown", deferred: false, deferredInferred: false, deferredFor: "none", activeFallback: false, sinceAckMs: -1, inflight: "none", pendingActive: false, siblings: false,
};

const lastSwitch = new Map<string, Switch>();
const byTrigger = () => Object.fromEntries(TRIGGERS.map((t) => [t, 0])) as Record<(typeof TRIGGERS)[number], number>;
const empty = () => ({ back: 0, backHeld: 0, backWithPictureInPicture: 0, backAfterNativePress: 0, backDeferred: 0, backActiveFallback: 0, backBy: byTrigger(), elsewhere: 0 });
let counts = empty();

const selectedIn = (s: BrowserState, windowId: string): string | undefined => {
  const w = s.windows[windowId];
  return w ? w.activeTabIds[w.profileId] : undefined;
};

function changedSelections(prev: BrowserState, s: BrowserState): [string, string, string][] {
  const out: [string, string, string][] = [];
  if (prev.windows === s.windows) return out;
  for (const windowId of Object.keys(s.windows)) {
    const before = selectedIn(prev, windowId);
    const after = selectedIn(s, windowId);
    if (before && after && before !== after && prev.windows[windowId]?.profileId === s.windows[windowId]!.profileId) out.push([windowId, before, after]);
  }
  return out;
}

export const switchedWindows = (prev: BrowserState, s: BrowserState) => changedSelections(prev, s).map(([windowId]) => windowId);

function forgetSettled(s: BrowserState, now: number) {
  for (const [windowId, last] of lastSwitch) if (!s.windows[windowId] || now - last.at > BOUNCE_WINDOW_MS) lastSwitch.delete(windowId);
}

export function recordSelectionByApp(prev: BrowserState, s: BrowserState, consent: ConsentToken | null, now = Date.now()) {
  forgetSettled(s, now);
  for (const [windowId, from, to] of changedSelections(prev, s))
    lastSwitch.set(windowId, { from, to, at: now, nativePress: switchingPress() > 0, consent, acked: false, judged: false });
}

export const recordAppSelection = (prev: BrowserState, s: BrowserState) => recordSelectionByApp(prev, s, consentToken());

export const heldSwitchCount = () => lastSwitch.size;

export function judgeStripSelection(prev: BrowserState, s: BrowserState, now = Date.now(), notes: ReadonlyMap<string, StripNote> = new Map()) {
  for (const [windowId, from, to] of changedSelections(prev, s)) {
    const last = lastSwitch.get(windowId);
    if (!last || last.judged) continue;
    last.judged = true;
    if (from !== last.to || now - last.at > BOUNCE_WINDOW_MS) continue;
    noteBounce(s, last, to, now, notes.get(windowId) ?? UNKNOWN_NOTE, false);
  }
  forgetSettled(s, now);
}

export function noteChoiceAcked(s: BrowserState, chosen: string) {
  const tab = s.tabs[chosen];
  const last = tab && lastSwitch.get(tab.windowId);
  if (last && last.to === chosen) last.acked = true;
}

export function heldChoice(s: BrowserState, reported: string | undefined, now = Date.now()): string | null {
  const tab = reported ? s.tabs[reported] : undefined;
  const last = tab && lastSwitch.get(tab.windowId);
  if (!tab || !last || !last.acked || last.nativePress || last.from !== reported || now - last.at > BOUNCE_WINDOW_MS) return null;
  if (!s.tabs[last.to] || selectedIn(s, tab.windowId) !== last.to || useMedia.getState().pipOpen[last.from]) return null;
  return last.to;
}

export function judgeHeldSelection(s: BrowserState, chosen: string, left: string, now = Date.now(), note: StripNote = UNKNOWN_NOTE) {
  const last = lastSwitch.get(s.tabs[chosen]?.windowId ?? "");
  if (!last || last.judged || last.to !== chosen || last.from !== left || now - last.at > BOUNCE_WINDOW_MS) return;
  last.judged = true;
  noteBounce(s, last, left, now, note, true);
}

function noteBounce(s: BrowserState, last: Switch, to: string, now: number, note: StripNote, held: boolean) {
  const back = to === last.from;
  const pictureInPicture = back && !!useMedia.getState().pipOpen[to];
  const tile = s.tabs[to]?.pin?.as === "tile";
  const { consent } = last;
  counted(consent, () => {
    if (!back) return void counts.elsewhere++;
    counts.back++;
    if (held) counts.backHeld++;
    counts.backBy[note.trigger]++;
    if (pictureInPicture) counts.backWithPictureInPicture++;
    if (last.nativePress) counts.backAfterNativePress++;
    if (note.deferred) counts.backDeferred++;
    if (note.activeFallback) counts.backActiveFallback++;
  });
  queueLog("warn", back ? "Chromium's tab strip selected the tab the user had just left" : "Chromium's tab strip selected another tab right after a switch", {
    ms: now - last.at, nativePress: last.nativePress, pictureInPicture, tile, held, ...note,
  }, consent);
}

export function takeStripBounceCounts() {
  const taken = counts;
  counts = empty();
  return {
    strip_bounces_back: taken.back,
    strip_bounces_back_held: taken.backHeld,
    strip_bounces_back_pip: taken.backWithPictureInPicture,
    strip_bounces_back_native_press: taken.backAfterNativePress,
    strip_bounces_back_deferred: taken.backDeferred,
    strip_bounces_back_active_fallback: taken.backActiveFallback,
    ...(Object.fromEntries(TRIGGERS.map((t) => [`strip_bounces_back_${t}`, taken.backBy[t]])) as Record<`strip_bounces_back_${(typeof TRIGGERS)[number]}`, number>),
    strip_bounces_elsewhere: taken.elsewhere,
  };
}
