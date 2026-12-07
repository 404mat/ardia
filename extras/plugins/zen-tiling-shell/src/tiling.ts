export const MAX_PANES = 4;
export const START_PANES = 2;
export const NEW_TAB_URL = "ardia://newtab";

export type Tiling = { panes: string[]; focus: number };
export type Rect = { x: number; y: number; width: number; height: number };
export type Action = "split" | "close" | "focusNext" | "focusPrevious";
export type TabLike = { id: string; windowId: string };
export type Host = {
  tabs: () => TabLike[];
  active: () => TabLike | null;
  open: (url: string) => Promise<string | null>;
};
export type EventLike<T> = { on: (listener: (payload: T) => void) => unknown };
export type Events = {
  command: EventLike<{ command: string }>;
  opened: EventLike<TabLike>;
  closed: EventLike<{ id: string }>;
  activeChanged: EventLike<TabLike | null>;
};

const COMMANDS: Record<string, Action> = {
  "zen.split": "split",
  "zen.close": "close",
  "zen.focusNext": "focusNext",
  "zen.focusPrevious": "focusPrevious",
};

export function actionFor(command: string): Action | null {
  return Object.prototype.hasOwnProperty.call(COMMANDS, command) ? COMMANDS[command] : null;
}

export function empty(): Tiling {
  return { panes: [], focus: 0 };
}

function unique(ids: string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const id of ids) {
    if (typeof id !== "string" || id === "" || seen.has(id)) continue;
    seen.add(id);
    out.push(id);
  }
  return out;
}

function clampFocus(panes: string[], focus: number): number {
  if (panes.length === 0 || !Number.isFinite(focus)) return 0;
  return Math.min(Math.max(Math.trunc(focus), 0), panes.length - 1);
}

export function seed(active: string | null, tabs: string[], want: number = START_PANES): Tiling {
  const order = unique([...(active ? [active] : []), ...tabs]);
  const count = Number.isFinite(want) ? Math.min(Math.max(Math.trunc(want), 1), MAX_PANES) : 1;
  return { panes: order.slice(0, count), focus: 0 };
}

export function spare(tiling: Tiling, tabs: string[]): string | null {
  return unique(tabs).find((id) => !tiling.panes.includes(id)) ?? null;
}

export function split(tiling: Tiling, tab: string): Tiling {
  if (!tab || tiling.panes.includes(tab) || tiling.panes.length >= MAX_PANES) return tiling;
  const at = tiling.panes.length === 0 ? 0 : clampFocus(tiling.panes, tiling.focus) + 1;
  return { panes: [...tiling.panes.slice(0, at), tab, ...tiling.panes.slice(at)], focus: at };
}

export function closeAt(tiling: Tiling, index: number): Tiling {
  if (tiling.panes.length <= 1 || !Number.isInteger(index) || index < 0 || index >= tiling.panes.length) {
    return tiling;
  }
  const panes = tiling.panes.filter((_, at) => at !== index);
  const focus = tiling.focus > index ? tiling.focus - 1 : tiling.focus;
  return { panes, focus: clampFocus(panes, focus) };
}

export function close(tiling: Tiling): Tiling {
  return closeAt(tiling, clampFocus(tiling.panes, tiling.focus));
}

export function focusAt(tiling: Tiling, index: number): Tiling {
  if (!Number.isInteger(index) || index < 0 || index >= tiling.panes.length) return tiling;
  return { panes: tiling.panes, focus: index };
}

export function focusNext(tiling: Tiling): Tiling {
  const count = tiling.panes.length;
  if (count === 0) return tiling;
  return { panes: tiling.panes, focus: (clampFocus(tiling.panes, tiling.focus) + 1) % count };
}

export function focusPrevious(tiling: Tiling): Tiling {
  const count = tiling.panes.length;
  if (count === 0) return tiling;
  return { panes: tiling.panes, focus: (clampFocus(tiling.panes, tiling.focus) + count - 1) % count };
}

export function forget(tiling: Tiling, tab: string): Tiling {
  const index = tiling.panes.indexOf(tab);
  if (index < 0) return tiling;
  const panes = tiling.panes.filter((id) => id !== tab);
  const focus = tiling.focus > index ? tiling.focus - 1 : tiling.focus;
  return { panes, focus: clampFocus(panes, focus) };
}

export function adopt(tiling: Tiling, tabs: string[], active: string | null): Tiling {
  const live = new Set(unique(tabs));
  const panes = tiling.panes.filter((id) => live.has(id));
  if (panes.length === 0) return seed(active, [...live]);
  if (panes.length === tiling.panes.length) return tiling;
  return { panes, focus: clampFocus(panes, tiling.focus) };
}

export function same(a: Tiling, b: Tiling): boolean {
  return a.focus === b.focus && a.panes.length === b.panes.length && a.panes.every((id, at) => b.panes[at] === id);
}

export function columnsOf(count: number): number[][] {
  const n = Number.isFinite(count) ? Math.min(Math.max(Math.trunc(count), 0), MAX_PANES) : 0;
  if (n === 0) return [];
  if (n === 1) return [[0]];
  if (n === 2) return [[0], [1]];
  if (n === 3) return [[0], [1, 2]];
  return [[0, 2], [1, 3]];
}

function finiteSize(value: number): number {
  return Number.isFinite(value) && value > 0 ? value : 0;
}

export function edges(length: number, parts: number, gap: number): [number, number][] {
  const size = finiteSize(length);
  const count = Math.max(Math.trunc(Number.isFinite(parts) ? parts : 1), 1);
  const space = count > 1 ? Math.min(finiteSize(gap), size / (count - 1)) : 0;
  const usable = Math.max(size - space * (count - 1), 0);
  const out: [number, number][] = [];
  for (let at = 0; at < count; at++) {
    const start = Math.round((usable * at) / count + space * at);
    const end = Math.max(Math.round((usable * (at + 1)) / count + space * at), start);
    out.push([start, end]);
  }
  return out;
}

export function layout(count: number, width: number, height: number, gap: number = 8): Rect[] {
  const columns = columnsOf(count);
  const rects: Rect[] = [];
  const across = edges(width, columns.length, gap);
  columns.forEach((column, at) => {
    const [left, right] = across[at];
    const down = edges(height, column.length, gap);
    column.forEach((pane, row) => {
      const [top, bottom] = down[row];
      rects[pane] = { x: left, y: top, width: right - left, height: bottom - top };
    });
  });
  return rects;
}

export class Store {
  state: Tiling = empty();
  wired = false;
  listeners = new Set<(next: Tiling) => void>();

  subscribe(listener: (next: Tiling) => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  set(next: Tiling): void {
    if (same(next, this.state)) return;
    this.state = next;
    for (const listener of [...this.listeners]) listener(next);
  }

  update(change: (tiling: Tiling) => Tiling): void {
    this.set(change(this.state));
  }
}

export function shared(): Store {
  const holder = globalThis as unknown as { __zenTiling?: Store };
  if (!holder.__zenTiling) holder.__zenTiling = new Store();
  return holder.__zenTiling;
}

export function windowTabs(host: Host): string[] {
  const all = host.tabs();
  const here = host.active();
  const window = here ? here.windowId : all.length > 0 ? all[0].windowId : null;
  return all.filter((tab) => tab.windowId === window).map((tab) => tab.id);
}

export function sync(store: Store, host: Host): void {
  const here = host.active();
  store.update((tiling) => adopt(tiling, windowTabs(host), here ? here.id : null));
}

export async function addPane(store: Store, host: Host): Promise<void> {
  if (store.state.panes.length >= MAX_PANES) return;
  const next = spare(store.state, windowTabs(host)) ?? (await host.open(NEW_TAB_URL));
  if (next) store.update((tiling) => split(tiling, next));
}

export async function run(store: Store, host: Host, action: Action): Promise<void> {
  if (action === "split") await addPane(store, host);
  else if (action === "close") store.update(close);
  else if (action === "focusNext") store.update(focusNext);
  else store.update(focusPrevious);
}

export function wire(store: Store, host: Host, events: Events): boolean {
  if (store.wired) return false;
  store.wired = true;
  events.command.on((event) => {
    const action = actionFor(event.command);
    if (action) run(store, host, action).catch(() => {});
  });
  events.opened.on(() => sync(store, host));
  events.closed.on((event) => {
    store.update((tiling) => forget(tiling, event.id));
    sync(store, host);
  });
  events.activeChanged.on(() => sync(store, host));
  sync(store, host);
  if (store.state.panes.length < START_PANES) addPane(store, host).catch(() => {});
  return true;
}
