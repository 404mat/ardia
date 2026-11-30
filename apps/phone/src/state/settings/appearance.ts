import { useMemo } from "react";
import { Appearance, useColorScheme } from "react-native";
import { create } from "zustand";
import { appearanceSummary, appliedDark, chromeStyle, macLookOf, preferredScheme, type ChromeStyle, type PreferredScheme } from "../../lib/appearance";
import type { Design } from "../../lib/design";
import { activeCustomLook, themedScheme, type CustomLook } from "../../lib/profileLook";
import { overrideColorScheme, overridePageScheme } from "../../platform/look";
import { useReduceTransparency } from "../app/systemLook";
import { syncData, useSync } from "../sync/store";
import { shownProfile } from "../sync/syncRules";
import { currentPreferences, usePreferences } from "./store";
import { currentCustomTheme, useCustomTheme, useThemeDraft } from "./themeDraft";
import { syncOffered } from "../../platform/system";

export const useAppearanceDesign = create<{ design: Design }>()(() => ({ design: "original" }));

export const usePageDark = create<{ dark: boolean | null }>()(() => ({ dark: null }));

export const notePageDark = (dark: boolean) => usePageDark.setState({ dark });

export const useMacLook = () => useSync((s) => macLookOf(s.status.isEnabled, s.view.look));

function useActiveCustomLook(): CustomLook | null {
  const choice = usePreferences((p) => p.colorChoice);
  const theme = useCustomTheme();
  const enabled = useSync((s) => s.status.isEnabled);
  const profile = useSync((s) => shownProfile(s.view, s.status));
  return useMemo(() => activeCustomLook(choice, theme, enabled, profile), [choice, theme, enabled, profile]);
}

function currentActiveCustomLook(theme = currentCustomTheme()): CustomLook | null {
  const { status, view } = syncData();
  return activeCustomLook(currentPreferences().colorChoice, theme, status.isEnabled, shownProfile(view, status));
}

const schemeFor = (design: Design, preferred: PreferredScheme, custom: CustomLook | null): PreferredScheme => (design === "material" ? preferred : themedScheme(custom, preferred));

export function usePreferredScheme(): PreferredScheme {
  const design = useAppearanceDesign((s) => s.design);
  const choice = usePreferences((p) => p.schemeChoice);
  const custom = useActiveCustomLook();
  return schemeFor(design, preferredScheme(design, choice, useMacLook()), custom);
}

function currentChosenScheme(): PreferredScheme {
  const { status, view } = syncData();
  return preferredScheme(useAppearanceDesign.getState().design, currentPreferences().schemeChoice, macLookOf(status.isEnabled, view.look));
}

function currentPreferredScheme(theme = currentCustomTheme()): PreferredScheme {
  return schemeFor(useAppearanceDesign.getState().design, currentChosenScheme(), currentActiveCustomLook(theme));
}


export const themeFixesScheme = (): boolean => currentPreferredScheme() !== currentChosenScheme();

export function currentDarkScheme(): boolean {
  return appliedDark(currentPreferredScheme(), Appearance.getColorScheme() === "dark");
}

export function usePageDarkScheme(): boolean {
  const reported = usePageDark((s) => s.dark);
  const design = useAppearanceDesign((s) => s.design);
  const choice = usePreferences((p) => p.schemeChoice);
  const chosen = preferredScheme(design, choice, useMacLook());
  const system = useColorScheme() === "dark";
  return reported ?? appliedDark(chosen, system);
}

export function useDarkScheme(): boolean {
  const system = useColorScheme() === "dark";
  return appliedDark(usePreferredScheme(), system);
}

export function useChromeStyle(): ChromeStyle {
  const design = useAppearanceDesign((s) => s.design);
  const choice = usePreferences((p) => p.interfaceStyle);
  const reduceTransparency = useReduceTransparency();
  return chromeStyle(design, choice, useMacLook(), reduceTransparency);
}

export const useGlassClarity = () => usePreferences((p) => p.glassClarity);

export function useAppearanceSummary(colorName: (choice: string) => string): string {
  const color = usePreferences((p) => p.colorChoice);
  const style = usePreferences((p) => p.interfaceStyle);
  const scheme = usePreferences((p) => p.schemeChoice);
  return appearanceSummary(color === null ? null : colorName(color), style, scheme, syncOffered());
}

let overridden: PreferredScheme = null;
let pageScheme: PreferredScheme | undefined;
let following = false;

function applyColorScheme() {
  const pages = currentChosenScheme();
  if (pages !== pageScheme) {
    pageScheme = pages;
    void overridePageScheme(pages).then((dark) => {
      if (dark !== null && pageScheme === pages) notePageDark(dark);
    });
  }
  const next = currentPreferredScheme();
  if (next === overridden) return;
  overridden = next;
  overrideColorScheme(next);
}

export function setAppearanceDesign(design: Design) {
  useAppearanceDesign.setState({ design });
  if (!following) {
    following = true;
    usePreferences.subscribe(applyColorScheme);
    useSync.subscribe(applyColorScheme);
    useThemeDraft.subscribe(applyColorScheme);
  }
  applyColorScheme();
}
