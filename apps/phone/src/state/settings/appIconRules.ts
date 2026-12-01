import { create } from "zustand";
import { DEFAULT_APP_ICON, isAppIcon, offeredAppIcons } from "../../lib/appIcons.ts";

export type AppIconNative = {
  choices(): Promise<string[]>;
  current(): Promise<string>;
  choose(id: string): Promise<string>;
};

export type AppIconState = { offered: string[]; current: string; loaded: boolean };

export type AppIconEffects = { changed: (id: string) => void; failed: () => void };

const knownOr = (id: string, fallback: string) => (isAppIcon(id) ? id : fallback);

export function createAppIconStore(native: AppIconNative, effects: AppIconEffects) {
  const store = create<AppIconState>()(() => ({ offered: [], current: DEFAULT_APP_ICON, loaded: false }));
  let changing = 0;

  async function load() {
    const seen = changing;
    try {
      const [choices, current] = await Promise.all([native.choices(), native.current()]);
      if (seen !== changing) return;
      store.setState({ offered: offeredAppIcons(choices), current: knownOr(current, DEFAULT_APP_ICON), loaded: true });
    } catch {
      if (seen === changing) store.setState({ offered: [], current: DEFAULT_APP_ICON, loaded: true });
    }
  }

  async function choose(id: string) {
    const { current: before, offered } = store.getState();
    if (id === before || !offered.includes(id)) return;
    changing += 1;
    const attempt = changing;
    store.setState({ current: id });
    try {
      const now = knownOr(await native.choose(id), id);
      if (attempt === changing) store.setState({ current: now });
      effects.changed(now);
    } catch {
      if (attempt !== changing) return effects.failed();
      store.setState({ current: before });
      effects.failed();
      const now = await native.current().catch(() => before);
      if (attempt === changing) store.setState({ current: knownOr(now, before) });
    }
  }

  return { store, load, choose };
}
