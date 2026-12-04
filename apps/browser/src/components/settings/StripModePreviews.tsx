import { useEffect, useRef, useState } from "react";
import { Animated, StyleSheet, View } from "react-native";
import { capsule, curve, space, Symbol, Text, tabularNums, useTheme } from "../ui";
import { reduceMotion } from "../ui/reduceMotion";
import { MiniWindow } from "./MiniWindow";
import { stripModePreview as P } from "./tokens";
import { useSettingsColors } from "./useSettingsColors";
import type { Settings } from "../../state/settings/settings";

type Look = { bar: string; accent: string; faint: string; window: string; page: string; ink: string };

function useLook(): Look {
  const theme = useTheme();
  const look = useSettingsColors();
  return { bar: look.miniBar, accent: theme.formAccent, faint: `${look.miniBar}${P.faintAlpha}`, window: look.miniWindow, page: look.miniPage, ink: theme.textSecondary };
}

function useTimeline(): Animated.Value {
  const value = useRef(new Animated.Value(0)).current;
  useEffect(() => {
    if (reduceMotion()) return void value.setValue(1);
    const loop = Animated.loop(Animated.timing(value, { toValue: 1, duration: P.geniusLoopMs, easing: curve.linear, useNativeDriver: false, isInteraction: false }));
    loop.start();
    return () => loop.stop();
  }, []);
  return value;
}

const phase = (t: Animated.Value, [from, to]: readonly [number, number]) => t.interpolate({ inputRange: [0, from, to, P.resetAt, 1], outputRange: [0, 0, 1, 1, 0], extrapolate: "clamp" });

function Strip({ look, children, count }: { look: Look; children: React.ReactNode; count?: string }) {
  return (
    <View style={STRIP}>
      <View style={TABS}>{children}</View>
      <View style={[PLUS, { backgroundColor: look.bar }]} />
      {count ? (
        <View style={[COUNT, { backgroundColor: look.faint }]}>
          <Text size="caption" weight="semibold" color={look.ink} style={tabularNums}>
            {count}
          </Text>
        </View>
      ) : null}
    </View>
  );
}

function SimpleStrip({ look }: { look: Look }) {
  const [active, setActive] = useState(1);
  useEffect(() => {
    if (reduceMotion()) return;
    const timer = setInterval(() => setActive((i) => (i % (P.simpleTabs - 2)) + 1), P.switchMs);
    return () => clearInterval(timer);
  }, []);
  return (
    <Strip look={look} count={P.simpleCount}>
      {Array.from({ length: P.simpleTabs }, (_, i) => (
        <View key={i} style={[TAB, { width: P.tab, backgroundColor: i === active ? look.accent : look.bar, opacity: i === P.simpleTabs - 1 ? P.edgeFade : 1 }]} />
      ))}
    </Strip>
  );
}

function GeniusStrip({ look }: { look: Look }) {
  const t = useTimeline();
  const [fold, open, play] = P.geniusPhases.map((range) => phase(t, range));
  const folded = fold!.interpolate({ inputRange: [0, 1], outputRange: [P.tab, P.folded] });
  const opened = open!.interpolate({ inputRange: [0, 1], outputRange: [0, P.tab] });
  const gap = open!.interpolate({ inputRange: [0, 1], outputRange: [-P.gap, 0] });
  return (
    <Strip look={look} count={P.geniusCount}>
      {P.geniusTabs.map((kind, i) => (
        <View key={i} style={ROW}>
          <Animated.View style={[TAB, { width: kind === "sleeper" ? folded : P.tab, backgroundColor: kind === "active" ? look.accent : kind === "sleeper" ? look.faint : look.bar }]} />
          {kind === "active" ? <Animated.View style={[TAB, { width: opened, marginLeft: gap, backgroundColor: look.bar, opacity: open }]} /> : null}
        </View>
      ))}
      <Animated.View style={[SPEAKER, { opacity: play }]}>
        <Symbol name="speaker.wave.2.fill" size={P.speaker} color={look.accent} style={{ width: P.speaker + 2, height: P.speaker + 2 }} />
      </Animated.View>
    </Strip>
  );
}

function ClassicStrip({ look }: { look: Look }) {
  return (
    <Strip look={look}>
      {P.classicWidths.map((w, i) => (
        <View key={i} style={[TAB, { width: w, backgroundColor: i === 1 ? look.accent : look.bar }]} />
      ))}
    </Strip>
  );
}

export function TabStripModePreview({ mode }: { mode: Settings["tabStripMode"] }) {
  const look = useLook();
  const strip = mode === "genius" ? <GeniusStrip look={look} /> : mode === "simple" ? <SimpleStrip look={look} /> : <ClassicStrip look={look} />;
  return <MiniWindow size="l" layout="none" look={{ window: look.window, bar: look.bar, page: look.page }} overlay={<View style={OVERLAY}>{strip}</View>} />;
}

const OVERLAY = { ...StyleSheet.absoluteFillObject, paddingHorizontal: P.inset, paddingTop: P.top } as const;
const STRIP = { flexDirection: "row", alignItems: "center", height: P.height, gap: P.gap } as const;
const TABS = { flex: 1, flexDirection: "row", alignItems: "center", gap: P.gap, overflow: "hidden" } as const;
const ROW = { flexDirection: "row", gap: P.gap } as const;
const TAB = { height: P.height, borderRadius: capsule(P.height) } as const;
const PLUS = { width: P.height, height: P.height, borderRadius: capsule(P.height) } as const;
const COUNT = { height: P.height + 2, paddingHorizontal: space.xxs, borderRadius: capsule(P.height + 2), justifyContent: "center" } as const;
const SPEAKER = { position: "absolute", right: 0, top: -1 } as const;
