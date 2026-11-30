import type { SettingsMeta } from "./settings";

type Upgraded<S> = { settings: S | undefined; settingsMeta: SettingsMeta };

export function withStagedTabStripKept<S extends object>(saved: S | undefined, meta: SettingsMeta): Upgraded<S> {
  if (!saved || "tabStripMode" in saved) return { settings: saved, settingsMeta: meta };
  return { settings: { ...saved, tabStripMode: "classic" }, settingsMeta: meta };
}
