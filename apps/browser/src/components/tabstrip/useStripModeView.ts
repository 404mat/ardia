import { useEffect, useRef, useState } from "react";
import { workspaceSnapshot } from "../../state/browser/current";
import { detourKey, followActivation, forgetDetours, takeForegroundLink, takeReturn, type StripAnchor } from "../../state/tabs/detours";
import { noteTabStripFoldedSleepers } from "../../state/telemetry/tabStripCounts";
import { outOfView, playingAtEdges, wholeTabOffset, type SlotSpan } from "./stripModes";

type Edges = { left: string | null; right: string | null };
type Hidden = { left: number; right: number };

const NO_EDGES: Edges = { left: null, right: null };
const NO_HIDDEN: Hidden = { left: 0, right: 0 };
const SNAP_QUIET_MS = 260;

export type StripModeInputs = {
  windowId: string;
  profileId: string;
  even: boolean;
  genius: boolean;
  counted: boolean;
  current: boolean;
  activeId: string;
  folded: number;
  playing: ReadonlySet<string>;
  spans: () => SlotSpan[];
  snapLefts: () => number[];
  spanOf: (tabId: string) => readonly [number, number] | null;
  scroll: () => { x: number; clip: number; viewport: number; content: number };
  scrollTo: (x: number) => void;
  blocked: () => boolean;
  flare: number;
};

export function useStripModeView(inputs: StripModeInputs) {
  const latest = useRef(inputs);
  latest.current = inputs;
  const [hidden, setHidden] = useState(NO_HIDDEN);
  const [edges, setEdges] = useState(NO_EDGES);
  const snapTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const committed = useRef<SlotSpan[]>([]);
  const shownActive = useRef(inputs.activeId);
  const snapping = useRef(false);
  const [api] = useState(() => {
    const refresh = () => {
      const { even, genius, counted, playing, spans, spanOf, scroll } = latest.current;
      if (!even) return;
      const at = scroll();
      const view = { left: at.x + at.clip, right: at.x + at.viewport };
      const slots = spans();
      const next = counted ? outOfView(slots, view, spanOf) : NO_HIDDEN;
      setHidden((was) => (was.left === next.left && was.right === next.right ? was : next));
      const edge = genius && at.content > at.viewport + 0.5 ? playingAtEdges(slots, view, playing) : NO_EDGES;
      setEdges((was) => (was.left === edge.left && was.right === edge.right ? was : edge));
    };
    const snap = () => {
      const { even, blocked, scroll, snapLefts, scrollTo } = latest.current;
      if (!even || blocked()) return;
      const at = scroll();
      const x = wholeTabOffset(snapLefts(), at.x, Math.max(0, at.content - at.viewport));
      if (Math.abs(x - at.x) < 0.5) return;
      snapping.current = true;
      scrollTo(x);
      snapping.current = false;
    };
    const returnScroll = (activeId: string): number | null => {
      const { genius, windowId, profileId, spans, scroll } = latest.current;
      const back = genius ? takeReturn(detourKey(windowId, profileId), activeId) : null;
      if (!back?.leftmost) return null;
      const { tabId, shift } = back.leftmost;
      const slot = tabId === null ? null : spans().find((s) => s.tabIds.includes(tabId));
      if (tabId !== null && !slot) return null;
      const at = scroll();
      return slot ? Math.max(0, Math.min(slot.left - shift, Math.max(0, at.content - at.viewport))) : 0;
    };
    return {
      refresh,
      returnScroll,
      ownScroll: () => void (snapping.current || clearTimeout(snapTimer.current)),
      userScrolled: () => {
        clearTimeout(snapTimer.current);
        snapTimer.current = setTimeout(snap, SNAP_QUIET_MS);
      },
    };
  });
  const key = detourKey(inputs.windowId, inputs.profileId);
  useEffect(() => () => clearTimeout(snapTimer.current), []);
  useEffect(() => {
    const from = shownActive.current;
    shownActive.current = inputs.activeId;
    const tab = workspaceSnapshot().tabs[inputs.activeId];
    const justOpened = takeForegroundLink(inputs.activeId, tab?.lastActiveAt);
    if (!inputs.genius || !inputs.current) return;
    const { x, clip } = inputs.scroll();
    const slot = x < 0.5 ? null : committed.current.find((s) => s.left >= x + clip - 0.5);
    const leftmost: StripAnchor = slot ? { tabId: slot.tabIds[0]!, shift: slot.left - x } : { tabId: null, shift: 0 };
    followActivation(key, from, inputs.activeId, tab, justOpened, leftmost);
  }, [inputs.activeId]);
  useEffect(() => {
    committed.current = latest.current.spans();
    api.refresh();
  });
  useEffect(() => {
    if (!inputs.genius || !inputs.current) forgetDetours(key);
  }, [inputs.genius, inputs.current]);
  useEffect(() => () => forgetDetours(key), [key]);
  useEffect(() => {
    if (inputs.current && inputs.folded) noteTabStripFoldedSleepers(inputs.folded);
  }, [inputs.current, inputs.folded]);
  return { hidden, edges, ...api };
}
