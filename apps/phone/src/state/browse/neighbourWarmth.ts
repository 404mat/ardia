import { neighbourAt } from "../../lib/pagerPhysics";
import { findTab, type TabsData } from "../tabs/tabsState";

const NEIGHBOUR_STEPS = [-1, 1] as const;

export function neighboursToWarm(order: readonly string[], shown: string, tabs: TabsData, warmable: (url: string) => boolean): string[] {
  const wanted: string[] = [];
  for (const step of NEIGHBOUR_STEPS) {
    const id = neighbourAt(order, shown, step);
    if (!id || id === shown || wanted.includes(id)) continue;
    const tab = findTab(tabs, id);
    if (!tab || tab.isPrivate || !warmable(tab.url)) continue;
    wanted.push(id);
  }
  return wanted;
}
