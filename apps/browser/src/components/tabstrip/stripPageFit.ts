import type { StripEntry } from "../../state/tabs/topStrip";
import type { Dock } from "./model";
import { heldFolds, shouldRefold, type FoldCache } from "./stripModes";
import { EVEN_FIT, EVEN_LIMITS, layoutStrip, namesStayTight, stripFit, stripRoom, tabsOf, type StripFit, type TabWidths } from "./stripGroups";

type Measures = Parameters<typeof layoutStrip>[3];
type FitInputs = { entries: StripEntry[]; activeId: string; wideId: string; pageWidth: number; dock: Dock | null; newTabRoom: number; even: boolean; held: StripFit | undefined; tight: boolean; measuresAt: (tight: boolean) => Measures };

export function pageFit({ entries, activeId, wideId, pageWidth, dock, newTabRoom, even, held, tight, measuresAt }: FitInputs): { measures: Measures; fit: StripFit; tight: boolean } {
  const fitOf = (measures: Measures) => stripFit(entries, activeId, pageWidth, measures, dock, wideId);
  if (held) return { measures: measuresAt(tight), fit: held, tight };
  if (even) {
    const roomy = layoutStrip(entries, activeId, pageWidth, measuresAt(false), dock, undefined, wideId, EVEN_FIT.selectedMin, EVEN_FIT.titledMin, EVEN_FIT.compactMin, null, EVEN_LIMITS);
    const next = roomy.tabsEnd > stripRoom(pageWidth, newTabRoom);
    return { measures: measuresAt(next), fit: EVEN_FIT, tight: next };
  }
  const fit = fitOf(measuresAt(tight));
  const next = namesStayTight(tight, fit, () => fitOf(measuresAt(false)));
  return next === tight ? { measures: measuresAt(tight), fit, tight } : { measures: measuresAt(next), fit: fitOf(measuresAt(next)), tight: next };
}

type Wide = { tabId: string; slot: number };
export type Hold = { widths: TabWidths; end: number; tailEdge?: number; wide: Wide; needsTitle: (tabId: string) => boolean; fit: StripFit; folded?: ReadonlySet<string> };
export type LastLayout = Omit<Hold, "needsTitle" | "tailEdge"> & { count: number; pageWidth: number; lastSlot: string | undefined; ids: string[] };

export function heldAfterClose(held: Hold | null, last: LastLayout, entries: StripEntry[], needsTitle: (tabId: string) => boolean): Hold {
  const next = held ?? { widths: last.widths, end: last.end, wide: last.wide, needsTitle, fit: last.fit, folded: last.folded };
  const lastSlot = last.lastSlot;
  const stillThere = (e: StripEntry) => (e.kind === "dock" ? e.ids.includes(lastSlot!) || [...e.members.values()].some((ids) => ids.includes(lastSlot!)) : e.kind === "group" ? e.members.some((m) => tabsOf(m).includes(lastSlot!)) : tabsOf(e).includes(lastSlot!));
  return { ...next, tailEdge: lastSlot && !entries.some(stillThere) ? last.end : undefined };
}

export const NO_FOLDS: ReadonlySet<string> = new Set();
export const unfolded = (folded: ReadonlySet<string>) => (tabId: string) => !folded.has(tabId);
const ALWAYS = () => true;

type FoldInputs = { genius: boolean; even: boolean; holding: boolean; closedWhileIn: boolean; cache: FoldCache | null; entries: StripEntry[]; stripIds: string[]; pageWidth: number; activeId: string; heldFolded: ReadonlySet<string> | undefined; fold: () => ReadonlySet<string> };

const collapsedGroups = (entries: StripEntry[]) => entries.flatMap((e) => (e.kind === "group" && e.collapsed ? [e.id] : [])).join(",");

export function liveFolds({ genius, even, holding, closedWhileIn, cache, entries, stripIds, pageWidth, activeId, heldFolded, fold }: FoldInputs): { folded: ReadonlySet<string>; cache: FoldCache | null; needs: ((tabId: string) => boolean) | null } {
  if (!genius) return { folded: NO_FOLDS, cache: null, needs: even ? ALWAYS : null };
  const members = `${stripIds.join("\n")}|${collapsedGroups(entries)}`;
  const refold = !holding && !closedWhileIn && shouldRefold(cache, members, pageWidth, activeId);
  const folded = refold ? fold() : (heldFolded ?? cache?.folded ?? NO_FOLDS);
  return { folded, cache: refold ? { members, pageWidth, folded } : cache, needs: folded.size ? unfolded(folded) : ALWAYS };
}

export function withHeldFolds(held: Hold, before: readonly string[] | null, after: readonly string[], activeId: string): Hold {
  const folded = heldFolds(held.folded, before, after, activeId);
  return folded === held.folded ? held : { ...held, folded, needsTitle: unfolded(folded!) };
}
