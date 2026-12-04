export type StripAnchor = { tabId: string | null; shift: number };
export type Detour = { tabId: string; openerId: string; leftmost: StripAnchor | null };

const detours = new Map<string, Detour>();
const returns = new Map<string, { tabId: string; leftmost: StripAnchor | null }>();
const foregroundLinks = new Map<string, number>();
const FOREGROUND_LINKS_KEPT = 64;

export const detourKey = (windowId: string, profileId: string) => `${windowId}|${profileId}`;

export function noteForegroundLink(tabId: string, activatedAt: number) {
  foregroundLinks.set(tabId, activatedAt);
  if (foregroundLinks.size > FOREGROUND_LINKS_KEPT) foregroundLinks.delete(foregroundLinks.keys().next().value!);
}

export function takeForegroundLink(tabId: string, activatedAt: number | undefined): boolean {
  const at = foregroundLinks.get(tabId);
  foregroundLinks.delete(tabId);
  return at !== undefined && at === activatedAt;
}

export function followActivation(key: string, from: string, to: string, opened: { linkOpenerId?: string } | undefined, justOpened: boolean, leftmost: StripAnchor | null) {
  const pending = returns.get(key);
  if (pending && pending.tabId !== to) returns.delete(key);
  const current = detours.get(key);
  if (current?.tabId === to) return;
  if (justOpened && opened?.linkOpenerId === from && from) detours.set(key, { tabId: to, openerId: from, leftmost });
  else detours.delete(key);
}

export const detourOf = (key: string): Detour | undefined => detours.get(key);

export const stillDetourSource = (key: string, sourceId: string) => detours.get(key)?.openerId === sourceId;

export function sourceAfterClosing(detour: Detour | undefined, activeId: string, closing: ReadonlySet<string>, exists: (id: string) => boolean): string | null {
  if (!detour || detour.tabId !== activeId || !closing.has(activeId)) return null;
  if (closing.has(detour.openerId) || !exists(detour.openerId)) return null;
  return detour.openerId;
}

export function noteReturn(key: string, detour: Detour) {
  detours.delete(key);
  returns.set(key, { tabId: detour.openerId, leftmost: detour.leftmost });
}

export function takeReturn(key: string, activeId: string): { leftmost: StripAnchor | null } | null {
  const pending = returns.get(key);
  if (!pending || pending.tabId !== activeId) return null;
  returns.delete(key);
  return { leftmost: pending.leftmost };
}

export function forgetDetours(key: string) {
  detours.delete(key);
  returns.delete(key);
}
