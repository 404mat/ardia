type WarmableTab = { id: string; url: string; isPrivate: boolean };

export type SwipeLead = -1 | 0 | 1;

export function leadFrom(order: readonly string[], left: string | null, shown: string): SwipeLead {
  if (left === null || left === shown) return 0;
  const from = order.indexOf(left);
  const to = order.indexOf(shown);
  if (from < 0 || to < 0 || Math.abs(to - from) !== 1) return 0;
  return to > from ? 1 : -1;
}

export function neighboursToWarm(order: readonly string[], shown: string, tabOf: (id: string) => WarmableTab | null, warmable: (url: string) => boolean, lead: SwipeLead = 0): string[] {
  const at = order.indexOf(shown);
  if (at < 0) return [];
  const steps = lead === 0 ? [-1, 1] : [lead, -lead, 2 * lead];
  const wanted: string[] = [];
  for (const step of steps) {
    const id = order[at + step];
    if (!id || id === shown || wanted.includes(id)) continue;
    const tab = tabOf(id);
    if (!tab || tab.isPrivate || !warmable(tab.url)) continue;
    wanted.push(id);
  }
  return wanted;
}
