import { useSyncExternalStore } from "react";
import { setTrafficLightsCenter as placeTrafficLights, type LightsPlace } from "../../platform/windows";

export { closeWindow, focusWindow, onWindowEvent, raiseView, watchSidebarEdge } from "../../platform/windows";
export { discardKeyResponder, restoreKeyResponder, saveKeyResponder } from "../../platform/focus";

const placedLights = new Map<string, LightsPlace>();
const placedLightsWatchers = new Set<() => void>();
const pendingLightsClears = new Map<string, object>();

function applyTrafficLightsCenter(id: string, center: LightsPlace | null) {
  const before = placedLights.get(id);
  if (center) placedLights.set(id, center);
  else placedLights.delete(id);
  if (before?.[1] !== center?.[1]) for (const watcher of [...placedLightsWatchers]) watcher();
  return placeTrafficLights(id, center);
}

export function setTrafficLightsCenter(id: string, center: LightsPlace | null) {
  if (center) {
    pendingLightsClears.delete(id);
    return applyTrafficLightsCenter(id, center);
  }
  const clear = {};
  pendingLightsClears.set(id, clear);
  return Promise.resolve().then(() => {
    if (pendingLightsClears.get(id) !== clear) return;
    pendingLightsClears.delete(id);
    return applyTrafficLightsCenter(id, null);
  });
}

function watchPlacedLights(listener: () => void) {
  placedLightsWatchers.add(listener);
  return () => void placedLightsWatchers.delete(listener);
}

export function useTrafficLightsCenterY(windowId: string | null): number | null {
  return useSyncExternalStore(watchPlacedLights, () => (windowId ? (placedLights.get(windowId)?.[1] ?? null) : null));
}
