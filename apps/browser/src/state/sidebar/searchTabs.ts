import { useBrowser, type BrowserState } from "../browser/store";
import { tabTitle } from "../browser/model";
import type { GroupColor, Tab } from "../browser/types";
import { isPeekTab } from "../peek/peek";
import { sharedTabsIn, sharesTabs } from "../tabs/tabShare";
import { stripEntries } from "../tabs/stripEntries";
import { stripModeOf } from "../tabs/stripMode";
import { stripListSections, type ListSection } from "./stripList";

export type Row =
  | { kind: "tab"; id: string; title: string; url: string; favicon: string | null; icon: string | null; where: string | null; current: boolean }
  | { kind: "closed"; id: string; title: string; url: string; favicon: string | null; icon: string | null; detail: string; group?: { color: GroupColor | null } };

function candidates(s: BrowserState, windowId: string): { open: Row[]; closed: Row[] } {
  const w = s.windows[windowId];
  if (!w) return { open: [], closed: [] };
  const profileId = w.profileId;
  const shared = sharesTabs(s) ? sharedTabsIn(s.tabs, windowId) : null;
  const lastUsed = (t: Tab) => shared?.lastUsed(t) ?? t.lastActiveAt;
  const windowNumber = (id: string) => s.windowOrder.filter((x) => s.windows[x]?.kind !== "private" || x === windowId).indexOf(id) + 1;
  const open: Row[] = Object.values(s.tabs)
    .filter((t) => t.profileId === profileId && !isPeekTab(s, t.id) && !shared?.elsewhere(t))
    .sort((a, b) => lastUsed(b) - lastUsed(a))
    .map((t) => ({
      kind: "tab",
      id: t.id,
      title: tabTitle(t),
      url: t.url,
      favicon: t.favicon,
      icon: t.customIcon,
      where: t.windowId === windowId ? null : `Window ${windowNumber(t.windowId)}`,
      current: s.windows[t.windowId]?.activeTabIds[profileId] === t.id,
    }));
  const closed: Row[] = [
    ...s.closedTabs
      .filter((c) => c.tab.profileId === profileId)
      .map((c) => ({ kind: "closed" as const, id: c.id, title: tabTitle(c.tab), url: c.tab.url, favicon: c.tab.favicon, icon: c.tab.customIcon, detail: "", at: c.closedAt })),
    ...s.closedGroups.map((c) => ({
      kind: "closed" as const,
      id: c.id,
      title: c.group.name,
      url: c.tabs[0]?.url ?? "",
      favicon: c.tabs[0]?.favicon ?? null,
      icon: c.group.icon,
      group: { color: c.group.color ?? null },
      detail: c.tabs.length === 1 ? "Group · 1 tab" : `Group · ${c.tabs.length} tabs`,
      at: c.closedAt,
    })),
  ]
    .sort((a, b) => b.at - a.at)
    .map(({ at: _, ...row }) => row);
  return { open, closed };
}

export const searchCandidates = (windowId: string) => candidates(useBrowser.getState(), windowId);

const NO_PLAYING: ReadonlySet<string> = new Set();

export type StripListSection = { kind: ListSection["kind"] | "otherWindows"; rows: Row[] };

function stripOrder(s: BrowserState, windowId: string, profileId: string): string[] {
  return stripEntries(s, windowId, profileId).flatMap((e) =>
    e.kind === "dock" ? e.ids.flatMap((id) => e.members.get(id) ?? [id]) : e.kind === "group" ? e.members.flatMap((m) => (m.kind === "tab" ? [m.id] : m.tabIds)) : e.kind === "tab" ? [e.id] : e.tabIds,
  );
}

export function stripListOf(windowId: string, playing: ReadonlySet<string>): StripListSection[] | null {
  const s = useBrowser.getState();
  const w = s.windows[windowId];
  const mode = stripModeOf(s, windowId);
  if (!w || mode === "classic") return null;
  const { open } = candidates(s, windowId);
  const byId = new Map(open.map((r) => [r.id, r]));
  const order = [...new Set(stripOrder(s, windowId, w.profileId))].filter((id) => byId.has(id));
  const genius = mode === "genius";
  const sections = stripListSections(genius, order, genius ? playing : NO_PLAYING, (id) => s.tabs[id]?.lastActiveAt ?? 0, w.activeTabIds[w.profileId] ?? "");
  const inStrip = new Set(order);
  const elsewhere = open.filter((r) => !inStrip.has(r.id));
  return [
    ...sections.map((section) => ({ kind: section.kind, rows: section.ids.map((id) => byId.get(id)!) })),
    ...(elsewhere.length ? [{ kind: "otherWindows" as const, rows: elsewhere }] : []),
  ];
}
