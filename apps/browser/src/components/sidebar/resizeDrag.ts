import { Animated, type GestureResponderEvent } from "react-native";
import type { PanResponderCallbacks, PanResponderGestureState } from "react-native/Libraries/Interaction/PanResponder";
import { springs } from "../ui/motion";

const BAND = 36;
const BAND_SCALE = 90;

type ResizeBounds = { min: number; max: number };

const band = (over: number) => BAND * (1 - Math.exp(-over / BAND_SCALE));
const unband = (stretch: number) => -BAND_SCALE * Math.log(1 - Math.min(stretch, BAND - 0.01) / BAND);

export function rubberBand(width: number, { min, max }: ResizeBounds): number {
  if (width > max) return max + band(width - max);
  if (width < min) return min - band(min - width);
  return width;
}

export function unstretch(width: number, { min, max }: ResizeBounds): number {
  if (width > max) return max + unband(width - max);
  if (width < min) return min - unband(min - width);
  return width;
}

export const clampWidth = (width: number, { min, max }: ResizeBounds) => Math.min(max, Math.max(min, width));

export const sidebarResizeEnabled = (windowId: string, onboardingWindowId: string | null) => onboardingWindowId !== windowId;

export const grabbedWidth = (width: number, direction: 1 | -1, pointerFromEdge: number) => width + direction * pointerFromEdge;

export type ResizeDragOptions = ResizeBounds & {
  direction: 1 | -1;
  saved: () => number;
  pointerFromEdge?: (e: GestureResponderEvent) => number;
  onLive: (width: number | null) => void;
  onCommit: (width: number, dragged: boolean) => void;
};

export function resizeGesture(latest: { current: ResizeDragOptions }): PanResponderCallbacks & { cancel(): void } {
  let live: number | null = null;
  let rest = 0;
  let grabbed = 0;
  let dragged = false;
  let disposed = false;
  let spring: Animated.CompositeAnimation | null = null;
  const show = (width: number) => {
    if (disposed) return;
    live = width;
    latest.current.onLive(width);
  };
  const commit = (width: number) => {
    if (disposed) return;
    live = null;
    latest.current.onCommit(width, dragged);
    latest.current.onLive(null);
  };
  const cancel = () => {
    if (disposed) return;
    disposed = true;
    spring?.stop();
    spring = null;
    live = null;
    latest.current.onLive(null);
  };
  const at = (dx: number) => rubberBand((dragged ? grabbed : rest) + latest.current.direction * dx, latest.current);
  return {
    onStartShouldSetPanResponder: () => !disposed,
    onPanResponderGrant: (e: GestureResponderEvent) => {
      if (disposed) return;
      const { saved, direction, pointerFromEdge } = latest.current;
      const width = live ?? saved();
      dragged = live !== null;
      spring?.stop();
      spring = null;
      rest = unstretch(width, latest.current);
      grabbed = unstretch(grabbedWidth(width, direction, pointerFromEdge?.(e) ?? 0), latest.current);
      show(at(0));
    },
    onPanResponderMove: (_: GestureResponderEvent, g: PanResponderGestureState) => {
      if (disposed) return;
      if (g.dx !== 0) dragged = true;
      show(at(g.dx));
    },
    onPanResponderRelease: (_: GestureResponderEvent, g: PanResponderGestureState) => {
      if (disposed) return;
      const raw = at(g.dx);
      const target = clampWidth(raw, latest.current);
      if (raw === target) return commit(target);
      const value = new Animated.Value(raw);
      value.addListener(({ value: v }) => show(v));
      const mine = Animated.spring(value, { toValue: target, ...springs.bouncy, useNativeDriver: false });
      spring = mine;
      mine.start(({ finished }) => {
        value.removeAllListeners();
        if (!finished || disposed) return;
        spring = null;
        commit(target);
      });
    },
    onPanResponderTerminate: () => !disposed && commit(clampWidth(live ?? latest.current.saved(), latest.current)),
    onPanResponderTerminationRequest: () => false,
    cancel,
  };
}
