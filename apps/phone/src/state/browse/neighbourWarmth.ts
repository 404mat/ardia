type WarmableTab = { id: string; url: string; isPrivate: boolean };

const NEIGHBOUR_STEPS = [-1, 1] as const;

export function neighboursToWarm(order: readonly string[], shown: string, tabOf: (id: string) => WarmableTab | null, warmable: (url: string) => boolean): string[] {
  const at = order.indexOf(shown);
  if (at < 0) return [];
  const wanted: string[] = [];
  for (const step of NEIGHBOUR_STEPS) {
    const id = order[at + step];
    if (!id || id === shown || wanted.includes(id)) continue;
    const tab = tabOf(id);
    if (!tab || tab.isPrivate || !warmable(tab.url)) continue;
    wanted.push(id);
  }
  return wanted;
}
