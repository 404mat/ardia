import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Animated, Pressable, StyleSheet, View, type ViewStyle } from "react-native";
import { pageHostLabel } from "../../lib/url";
import { useTab } from "../../state/browser/hooks";
import { useBrowserWhile, useStoreWhile } from "../../state/tabs/tabWatch";
import type { ToolbarGeometry } from "../window/geometry";
import { useEasedColor } from "../ui/toolbarColors";
import { useSitePalette } from "./useSitePalette";
import { useToolbarHeld } from "../../state/app/transientUi";
import { addressFieldShownIn, revealToolbar, setToolbarPeek, toolbarMode, useToolbarAutoHide, type ToolbarMode } from "../../state/windows/toolbarAutoHide";
import { noteToolbarReveal } from "../../state/telemetry/usage";
import { Toolbar } from "./Toolbar";
import { curve, releaseNativeValue } from "../ui/motion";
import { reduceMotion, space, Text } from "../ui";
import { TOOLBAR_EDGE, TOOLBAR_MOTION } from "./tokens";
import { motionStep, pageCover, restStep, tallPage, type MotionValue, type TallPage } from "./toolbarMotion";
import { useToolbarRow } from "./useToolbarRow";
import { PAGE_IDENTITY_TAG } from "../../state/tabs/tabReveal";

const HIDE_MS = TOOLBAR_MOTION.hide;
const HIDE_EASING = curve.enter;
const SHOW_MS = TOOLBAR_MOTION.show;
const SHOW_EASING = curve.enter;
const PEEK_DELAY = 150;
const UNPEEK_DELAY = 250;
const SHRINK = 0.94;

export function useToolbarMode(tabId: string, windowId: string, enabled: boolean, hidden: boolean): ToolbarMode {
  const hides = enabled && hidden;
  const scrolledDown = useStoreWhile(useToolbarAutoHide, enabled && !hides, (s) => !!s.scrolledDown[tabId]);
  const down = enabled && (hides || scrolledDown);
  const peek = useStoreWhile(useToolbarAutoHide, down, (s) => !!s.peek[tabId]);
  const hasPage = useBrowserWhile(down, (s) => !!s.tabs[tabId]?.url);
  const held = useToolbarHeld(windowId, tabId, down);
  const needsBar = useLetGoLater(held, hides && hasPage);
  const mode = toolbarMode({ enabled, hidden: hides, hasPage, scrolledDown, peek, needsBar });
  useRevealCount(mode, hides, peek);
  return mode;
}

function useLetGoLater(held: boolean, lingers: boolean) {
  const [kept, setKept] = useState(held);
  if (held && !kept) setKept(true);
  useEffect(() => {
    if (held || !kept) return;
    if (!lingers) return void setKept(false);
    const timer = setTimeout(() => setKept(false), UNPEEK_DELAY);
    return () => clearTimeout(timer);
  }, [held, kept, lingers]);
  return held || (lingers && kept);
}

function useRevealCount(mode: ToolbarMode, hides: boolean, peek: boolean) {
  const was = useRef(mode);
  useEffect(() => {
    if (hides && was.current === "collapsed" && mode === "peek") noteToolbarReveal(peek ? "hover" : "focus");
    was.current = mode;
  }, [mode]);
}

type ToolbarMotion = {
  strip: number;
  bar: Animated.Value;
  fade: Animated.Value;
  groupStyle: Animated.WithAnimatedValue<ViewStyle>;
  bottomStyle: Animated.WithAnimatedValue<ViewStyle>;
  cover: { room: number; style: Animated.WithAnimatedValue<ViewStyle> };
};

export function useToolbarMotion({
  enabled,
  mode,
  extra,
  doc,
  strip,
}: {
  enabled: boolean;
  mode: ToolbarMode;
  extra: number;
  doc: string;
  strip: number;
}): ToolbarMotion {
  const collapsed = mode !== "shown";
  const row = useToolbarRow().height;
  const shownTop = row + extra;
  const room = shownTop - strip;
  const [tallState, setTall] = useState<TallPage>({ on: collapsed, doc });
  const tall = tallPage(tallState, { enabled, collapsed, doc });
  if (tall !== tallState) setTall(tall);
  const latest = useRef({ collapsed, doc });
  latest.current = { collapsed, doc };
  const fitShownPage = () => {
    if (!latest.current.collapsed) setTall({ on: false, doc: latest.current.doc });
  };

  const values = useRef<Record<MotionValue, Animated.Value>>(null as never);
  const initial = useRef({ page: collapsed ? 1 : 0, bar: mode === "collapsed" ? 1 : 0 }).current;
  if (!values.current) {
    values.current = {
      page: new Animated.Value(initial.page),
      laid: new Animated.Value(initial.page),
      bar: new Animated.Value(initial.bar),
      fade: new Animated.Value(initial.bar),
    };
    const { page, bar, fade } = values.current;
    for (const a of [page, bar, fade]) a.addListener(() => {});
  }
  const v = values.current;
  const translateY = useMemo(() => Animated.multiply(Animated.subtract(v.laid, v.page), room), [room]);
  const bottomShift = useMemo(() => (tall.on ? Animated.multiply(Animated.subtract(v.page, 1), room) : 0), [tall.on, room]);
  const cover = useMemo(() => {
    const line = pageCover({ row, extra, strip });
    const height = Animated.add(Animated.multiply(v.page, line.perPage), Animated.multiply(v.bar, line.perBar));
    const shift = height.interpolate({ inputRange: [0, line.room], outputRange: [-line.room, 0], extrapolate: "clamp" });
    return { room: line.room, style: { transform: [{ translateY: shift }] } };
  }, [row, extra, strip]);
  useEffect(() => {
    const keep = (a: Animated.Value, value: number) => Animated.timing(a, { toValue: value, duration: TOOLBAR_MOTION.settle, useNativeDriver: true });
    Animated.parallel([keep(v.page, initial.page), keep(v.laid, initial.page), keep(v.bar, initial.bar), keep(v.fade, initial.bar)]).start();
    return () => Object.values(v).forEach(releaseNativeValue);
  }, []);
  const was = useRef({ mode, enabled });
  useLayoutEffect(() => {
    const step = was.current.enabled === enabled ? motionStep(was.current.mode, mode, reduceMotion() === true) : restStep(mode);
    was.current = { mode, enabled };
    if (!step) return;
    for (const [name, value] of Object.entries(step.set)) v[name as MotionValue].setValue(value);
    const glides = Object.entries(step.glide).map(([name, value]) =>
      Animated.timing(v[name as MotionValue], { toValue: value, duration: step.show ? SHOW_MS : HIDE_MS, easing: step.show ? SHOW_EASING : HIDE_EASING, useNativeDriver: true }),
    );
    if (glides.length) Animated.parallel(glides, { stopTogether: false }).start(({ finished }) => finished && step.fit === "afterGlide" && fitShownPage());
    if (step.fit === "now") fitShownPage();
  }, [mode, enabled]);

  return {
    strip,
    bar: v.bar,
    fade: v.fade,
    groupStyle: {
      position: "absolute",
      left: 0,
      right: 0,
      top: (collapsed ? strip : shownTop) - extra,
      bottom: (tall.on ? strip : shownTop) - (collapsed ? strip : shownTop),
      transform: [{ translateY }],
    },
    bottomStyle: { transform: [{ translateY: bottomShift }] },
    cover,
  };
}

function useMovedOnce(mode: ToolbarMode) {
  const [moved, setMoved] = useState(mode !== "shown");
  if (!moved && mode !== "shown") setMoved(true);
  return moved;
}

export function AutoHideBackdrop({ tabId, mode, motion }: { tabId: string; mode: ToolbarMode; motion: Pick<ToolbarMotion, "bar" | "strip"> }) {
  const url = useTab(tabId, (t) => t?.url ?? "");
  const palette = useSitePalette(tabId);
  const band = useEasedColor(palette.background);
  const { bar, strip } = motion;
  const H = useToolbarRow().height;
  const moved = useMovedOnce(mode);
  const anim = useMemo(
    () =>
      moved && {
        bandScale: bar.interpolate({ inputRange: [0, 1], outputRange: [1, strip / H] }),
        bandLift: bar.interpolate({ inputRange: [0, 1], outputRange: [0, -(H - strip) / 2] }),
        dividerTop: bar.interpolate({ inputRange: [0, 1], outputRange: [0, -(H - strip)] }),
      },
    [moved, bar, H, strip],
  );
  return (
    <View pointerEvents="none" style={{ position: "absolute", left: 0, right: 0, top: 0, height: H }}>
      <Animated.View
        style={{ position: "absolute", left: 0, right: 0, top: 0, height: H, transform: anim ? [{ translateY: anim.bandLift }, { scaleY: anim.bandScale }] : undefined }}
      >
        <Animated.View style={[StyleSheet.absoluteFill, { backgroundColor: band }]} />
      </Animated.View>
      {url ? (
        <Animated.View
          style={{ position: "absolute", left: 0, right: 0, top: H - 1, height: 1, borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: palette.divider, transform: anim ? [{ translateY: anim.dividerTop }] : undefined }}
        />
      ) : null}
    </View>
  );
}

export function AutoHideToolbar({
  tabId,
  windowId,
  geometry,
  inSplit,
  focused,
  mode,
  motion,
}: {
  tabId: string;
  windowId: string;
  geometry: ToolbarGeometry;
  inSplit: boolean;
  focused: boolean;
  mode: ToolbarMode;
  motion: Pick<ToolbarMotion, "bar" | "fade" | "strip">;
}) {
  const url = useTab(tabId, (t) => t?.url ?? "");
  const palette = useSitePalette(tabId);
  const collapsed = mode === "collapsed";
  const modeNow = useRef(mode);
  modeNow.current = mode;

  const peekTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(peekTimer.current), [tabId]);
  const peekLater = (on: boolean, ms: number) => {
    clearTimeout(peekTimer.current);
    peekTimer.current = setTimeout(() => setToolbarPeek(tabId, on), ms);
  };

  const { bar, fade, strip } = motion;
  const H = useToolbarRow().height;
  const moved = useMovedOnce(mode);
  const anim = useMemo(
    () =>
      moved && {
        controls: fade.interpolate({ inputRange: [0, 0.2, 0.4, 0.6, 1], outputRange: [1, 0.45, 0.15, 0, 0] }),
        label: fade.interpolate({ inputRange: [0, 0.5, 1], outputRange: [0, 0, 1] }),
        shrink: [
          { translateY: bar.interpolate({ inputRange: [0, 1], outputRange: [0, -((1 - SHRINK) * H) / 2 - 3] }) },
          { scale: bar.interpolate({ inputRange: [0, 1], outputRange: [1, SHRINK] }) },
        ],
      },
    [moved, bar, fade, H],
  );
  const host = pageHostLabel(url);

  return (
    <View pointerEvents="box-none" style={{ position: "absolute", left: 0, right: 0, top: 0, height: H }}>
      <Animated.View
        pointerEvents={collapsed ? "none" : "box-none"}
        onMouseEnter={() => {
          if (modeNow.current !== "peek") return;
          clearTimeout(peekTimer.current);
          if (strip === 0) setToolbarPeek(tabId, true);
        }}
        onMouseLeave={() => modeNow.current === "peek" && peekLater(false, UNPEEK_DELAY)}
        style={{ position: "absolute", left: 0, right: 0, top: 0, height: H, opacity: anim ? anim.controls : 1, transform: anim ? anim.shrink : undefined }}
      >
        <Toolbar tabId={tabId} geometry={geometry} windowId={windowId} inSplit={inSplit} focused={focused} bare loadFill={addressFieldShownIn(mode)} />
      </Animated.View>
      {anim && strip === 0 && (
        <View pointerEvents={collapsed ? "auto" : "none"} style={{ position: "absolute", left: 0, right: 0, top: 0, height: TOOLBAR_EDGE.height }}>
          <Pressable
            accessible={false}
            onPress={() => {
              clearTimeout(peekTimer.current);
              setToolbarPeek(tabId, true);
            }}
            onHoverIn={() => modeNow.current === "collapsed" && peekLater(true, TOOLBAR_EDGE.delay)}
            onHoverOut={() => modeNow.current === "collapsed" && clearTimeout(peekTimer.current)}
            style={{ flex: 1 }}
          />
        </View>
      )}
      {anim && strip > 0 && (
        <Animated.View pointerEvents={collapsed ? "auto" : "none"} style={{ position: "absolute", left: 0, right: 0, top: 0, height: strip, opacity: anim.label }}>
          <Pressable
            nativeID={PAGE_IDENTITY_TAG}
            collapsable={false}
            onPress={() => {
              clearTimeout(peekTimer.current);
              revealToolbar(tabId);
            }}
            onHoverIn={() => modeNow.current === "collapsed" && peekLater(true, PEEK_DELAY)}
            onHoverOut={() => modeNow.current === "collapsed" && clearTimeout(peekTimer.current)}
            tooltip="Show Toolbar"
            style={{ flex: 1, alignItems: "center", justifyContent: "center", paddingHorizontal: space.l }}
          >
            <Text numberOfLines={1} ellipsizeMode="head" size="caption" weight="medium" color={palette.secondary}>
              {host}
            </Text>
          </Pressable>
        </Animated.View>
      )}
    </View>
  );
}
