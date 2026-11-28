import { EDGE_FADE } from "./tokens";

export type SlotSpan = { tabIds: readonly string[]; left: number; width: number };
export type StripView = { left: number; right: number };

export function outOfView(slots: readonly SlotSpan[], view: StripView, spanOf: (tabId: string) => readonly [number, number] | null): { left: number; right: number } {
  let left = 0;
  let right = 0;
  const shown = (l: number, w: number) => l >= view.left - 0.5 && l + w <= view.right + 0.5;
  for (const slot of slots) {
    if (shown(slot.left, slot.width)) continue;
    if (slot.left + slot.width <= view.left || slot.left >= view.right || slot.tabIds.length === 1) {
      if (slot.left + slot.width / 2 < view.left + (view.right - view.left) / 2) left += slot.tabIds.length;
      else right += slot.tabIds.length;
      continue;
    }
    for (const id of slot.tabIds) {
      const span = spanOf(id) ?? [slot.left, slot.width];
      if (shown(span[0], span[1])) continue;
      if (span[0] < view.left) left++;
      else right++;
    }
  }
  return { left, right };
}

export function playingAtEdges(slots: readonly SlotSpan[], view: StripView, playing: ReadonlySet<string>): { left: string | null; right: string | null } {
  let left: string | null = null;
  let right: string | null = null;
  if (!playing.size) return { left, right };
  for (const slot of slots) {
    const id = slot.tabIds.find((t) => playing.has(t));
    if (!id) continue;
    if (slot.left + slot.width <= view.left + EDGE_FADE / 2) left = id;
    else if (slot.left >= view.right - EDGE_FADE / 2 && right === null) right = id;
  }
  return { left, right };
}

export function wholeTabOffset(lefts: readonly number[], offset: number, max: number): number {
  if (offset <= 0.5 || offset >= max - 0.5) return offset;
  let best = offset;
  let gap = Infinity;
  for (const left of lefts) {
    const d = Math.abs(left - offset);
    if (d < gap) {
      gap = d;
      best = left;
    }
  }
  return Math.max(0, Math.min(max, best));
}

export function inheritClosedSlot(before: readonly string[], after: readonly string[], folded: ReadonlySet<string>): ReadonlySet<string> {
  const kept = new Set(after);
  const closedAt = before.findIndex((id) => !kept.has(id));
  if (closedAt < 0) return folded;
  const closedFolded = folded.has(before[closedAt]!);
  const into = after[closedAt] ?? after[closedAt - 1];
  if (!into || closedFolded || !folded.has(into)) return folded;
  const next = new Set(folded);
  next.delete(into);
  return next;
}

export type FoldCache = { members: string; pageWidth: number; folded: ReadonlySet<string> };

export function shouldRefold(cache: FoldCache | null, members: string, pageWidth: number, activeId: string): boolean {
  return !cache || cache.members !== members || cache.pageWidth !== pageWidth || cache.folded.has(activeId);
}

export function heldFolds(folded: ReadonlySet<string> | undefined, before: readonly string[] | null, after: readonly string[], activeId: string): ReadonlySet<string> | undefined {
  if (!folded?.size) return folded;
  const kept = before ? inheritClosedSlot(before, after, folded) : folded;
  if (!kept.has(activeId)) return kept;
  const unfoldedActive = new Set(kept);
  unfoldedActive.delete(activeId);
  return unfoldedActive;
}
