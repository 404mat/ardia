import { useEffect, useRef } from "react";
import type { StripEntry } from "../../state/tabs/topStrip";
import { noteTabStripChipsMeasured, noteTabStripCompact, noteTabStripHeldClose, noteTabStripHeldCloseStretch, noteTabStripOverflow, noteTabStripReadable, noteTabStripTitledTabs } from "../../state/telemetry/tabStripCounts";
import { tabsOf } from "./stripGroups";
import { COMPACT_CHIP } from "./tokens";

type StripCountInputs = {
  windowId: string;
  current: boolean;
  chipsMeasured: string;
  compact: boolean;
  readable: boolean;
  pinned: boolean;
  count: number;
  heldClose: boolean;
  stretched: boolean;
  entries: StripEntry[];
  needsTitle: (tabId: string) => boolean;
};

export const compactStrip = (current: boolean, chip: number, tabsShrink: boolean) => current && chip <= COMPACT_CHIP && tabsShrink;

export function useStripCounts({ windowId, current, chipsMeasured, compact, readable, pinned, count, heldClose, stretched, entries, needsTitle }: StripCountInputs) {
  const measuredBefore = useRef(chipsMeasured);
  useEffect(() => {
    if (measuredBefore.current === chipsMeasured) return;
    measuredBefore.current = chipsMeasured;
    if (current) noteTabStripChipsMeasured(windowId, performance.now());
  }, [chipsMeasured]);
  useEffect(() => {
    if (compact) noteTabStripCompact();
  }, [compact]);
  useEffect(() => {
    if (readable) noteTabStripReadable();
  }, [readable]);
  useEffect(() => {
    if (current && pinned) noteTabStripOverflow(count);
  }, [current, pinned, count]);
  useEffect(() => {
    if (heldClose) noteTabStripHeldClose();
    if (heldClose && stretched) noteTabStripHeldCloseStretch();
  }, [count]);
  const titledTabs = compact ? entries.reduce((n, e) => n + (e.kind === "dock" ? 0 : (e.kind === "group" ? e.members.flatMap(tabsOf) : tabsOf(e)).filter(needsTitle).length), 0) : 0;
  useEffect(() => {
    if (titledTabs) noteTabStripTitledTabs(titledTabs);
  }, [titledTabs]);
}
