import { useEffect } from "react";
import { glassClarityOffer, type GlassClarityOffer } from "../../lib/appearance";
import { settleGlassClarity } from "../../state/settings/actions";
import { useMacLook } from "../../state/settings/appearance";
import { usePreferences } from "../../state/settings/hooks";
import { useDesign, useReduceTransparency, usesGlass } from "../ui";

export const GLASS_CLARITY_STEP = 0.05;

export const GLASS_CLARITY_WORDS = {
  section: "Glass",
  clarity: "Clarity",
  accessibility: "Glass Clarity",
  frosted: "Frosted",
  standard: "Standard",
  clear: "Clear",
  footer: "How much of the page shows through the bar, menus and the player. Text stays readable even at Clear.",
  footerReduced: "Reduce Transparency in iOS Settings keeps the bar, menus and the player solid, so Clarity has nothing to change.",
} as const;

export const GLASS_CLARITY_ENDS = [GLASS_CLARITY_WORDS.frosted, GLASS_CLARITY_WORDS.clear] as const;

export function glassClarityText(clarity: number): string {
  const percent = Math.round(clarity * 100);
  if (percent <= 0) return GLASS_CLARITY_WORDS.frosted;
  if (percent >= 100) return GLASS_CLARITY_WORDS.clear;
  if (percent === 50) return GLASS_CLARITY_WORDS.standard;
  return `${percent}%`;
}

export function useGlassClarityOffer(): GlassClarityOffer {
  const design = useDesign();
  const choice = usePreferences((p) => p.interfaceStyle);
  const mac = useMacLook();
  const reduceTransparency = useReduceTransparency();
  return glassClarityOffer(design, choice, mac, reduceTransparency, usesGlass());
}

export const useSettlesGlassClarity = () => useEffect(() => settleGlassClarity, []);
