import { StyleSheet, Text, View } from "react-native";
import { mixColors, withAlpha } from "../../lib/color";
import type { InterfaceStyleChoice } from "../../lib/appearance";
import { capsule, ChromeSurface, FrostSource, GlassPrivacy, GlassSource, PlateInk, smoothCorners, space, Symbol, useProfileLook, useReduceTransparency, useTheme } from "../ui";
import { IncognitoEyes } from "../ui/IncognitoEyes";
import { useMaterialPreviewTheme } from "../ui/materialTheme";
import { MaterialBottomBarSurface } from "../ui/MaterialBottomBar";
import { materialBottomBar, materialShape, materialSize } from "../ui/materialTokens";
import { appearancePreviewInk } from "./appearancePreviewTokens";

const DECK_FROST = "interfaceDeckPreview";
const CONTROL = 17;
const GLYPH = 9;
const MATERIAL_PREVIEW_SCALE = 0.30;
const materialPreviewSize = (size: number) => size * MATERIAL_PREVIEW_SCALE;
const MATERIAL_GLYPH = materialPreviewSize(materialSize.icon);

export function InterfaceDeckPreview({ choice }: { choice: InterfaceStyleChoice | "material" }) {
  const theme = useTheme();
  const look = useProfileLook();
  const reduced = useReduceTransparency();
  const { scheme, dark: materialDark } = useMaterialPreviewTheme();
  const material = choice === "material";
  const surface = choice === "glass" && !reduced ? "glass" : "classic";
  const dark = material ? materialDark : theme.dark;
  const page = dark ? appearancePreviewInk.dark : appearancePreviewInk.light;
  const accent = material ? scheme.primary : look.swatch;
  const wash = mixColors(theme.canvas, accent, dark ? 0.22 : 0.20);
  const backdrop = `linear-gradient(135deg, ${theme.canvas}, ${wash})`;
  const sceneBase = material ? scheme.surface : theme.canvas;
  const backPage = mixColors(page.page, sceneBase, 0.55);
  const middlePage = mixColors(page.page, sceneBase, 0.28);
  const sceneColors = material ? { backgroundColor: scheme.surface } : { backgroundColor: theme.canvas, experimental_backgroundImage: backdrop };
  const cards = (
    <View style={[styles.scene, sceneColors]}>
      <View style={[styles.card, styles.backCard, { backgroundColor: backPage, borderColor: page.rule }]} />
      <View style={[styles.card, styles.middleCard, { backgroundColor: middlePage, borderColor: page.rule }]} />
      <View style={[styles.card, styles.frontCard, { backgroundColor: page.page, borderColor: page.rule }]}>
        <View style={[styles.line, { backgroundColor: page.rule }]} />
        <View style={[styles.line, styles.accentLine, { backgroundColor: withAlpha(accent, 0.55) }]} />
        <View style={[styles.line, styles.shortLine, { backgroundColor: page.line }]} />
      </View>
    </View>
  );
  return (
    <View testID={`interfaceDeckPreview:${choice}`} accessible={false} importantForAccessibility="no-hide-descendants" pointerEvents="none" style={styles.frame}>
      {material ? (
        <>
          {cards}
          <MaterialBottomBarSurface scheme={scheme} container={{ style: styles.materialBar }}>
            <View style={styles.materialControl}><IncognitoEyes incognito={false} size={MATERIAL_GLYPH} color={scheme.onSurfaceVariant} /></View>
            <View style={[styles.materialField, { backgroundColor: scheme.surfaceContainerHigh }]}>
              <Symbol name="magnifyingglass" size={MATERIAL_GLYPH} color={scheme.onSurfaceVariant} />
              <Text allowFontScaling={false} numberOfLines={1} style={[styles.materialSearch, { color: scheme.onSurfaceVariant }]}>Search Tabs</Text>
            </View>
            <View style={styles.materialControl}><Symbol name="plus" size={MATERIAL_GLYPH} color={scheme.onSurfaceVariant} /></View>
          </MaterialBottomBarSurface>
        </>
      ) : (
        <>
          {choice === "glass" ? <FrostSource name={DECK_FROST} style={StyleSheet.absoluteFill} collapsable={false}>{cards}</FrostSource> : cards}
          <GlassPrivacy value={false}>
            <GlassSource name={DECK_FROST}>
              <View style={styles.bar}>
                <ChromeSurface shape="circle" cornerRadius={capsule(CONTROL)} style={styles.icon} surface={surface} dark={dark} incognito={false} interactive={false} tellsTone={false}>
                  <PlateInk>{(plate) => <IncognitoEyes incognito={false} size={GLYPH} color={plate.chrome.foreground} />}</PlateInk>
                </ChromeSurface>
                <ChromeSurface shape="capsule" cornerRadius={capsule(CONTROL)} style={styles.field} surface={surface} dark={dark} incognito={false} interactive={false} tellsTone={false}>
                  <PlateInk>{(plate) => <Symbol name="magnifyingglass" size={GLYPH} color={plate.chrome.secondary} />}</PlateInk>
                </ChromeSurface>
                <ChromeSurface shape="circle" cornerRadius={capsule(CONTROL)} style={styles.icon} surface={surface} dark={dark} incognito={false} interactive={false} tellsTone={false}>
                  <PlateInk>{(plate) => <Symbol name="plus" size={GLYPH} color={plate.chrome.foreground} />}</PlateInk>
                </ChromeSurface>
              </View>
            </GlassSource>
          </GlassPrivacy>
        </>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { height: 72, borderRadius: 9, overflow: "hidden", ...smoothCorners },
  scene: { ...StyleSheet.absoluteFill, overflow: "hidden" },
  materialBar: {
    position: "absolute",
    bottom: materialPreviewSize(materialBottomBar.inset) + 2,
    left: materialPreviewSize(materialBottomBar.edge),
    right: materialPreviewSize(materialBottomBar.edge),
    height: materialPreviewSize(materialBottomBar.height),
    paddingHorizontal: materialPreviewSize(materialBottomBar.pad),
    gap: materialPreviewSize(materialBottomBar.gap),
    elevation: 1,
  },
  materialField: { flex: 1, height: materialPreviewSize(materialBottomBar.field), flexDirection: "row", alignItems: "center", borderRadius: materialShape.full, paddingLeft: 3, gap: 2 },
  materialControl: { width: materialPreviewSize(materialBottomBar.field), alignItems: "center", justifyContent: "center" },
  materialSearch: { fontSize: 5, flex: 1, includeFontPadding: false },
  card: { position: "absolute", top: -12, width: "70%", height: 52, borderWidth: StyleSheet.hairlineWidth, borderRadius: 8, justifyContent: "flex-end", padding: space.xs, gap: 3 },
  backCard: { left: "5%", height: 43 },
  middleCard: { left: "13%", height: 48 },
  frontCard: { right: "5%" },
  line: { height: 2, borderRadius: 1 },
  accentLine: { width: "83%" },
  shortLine: { width: "61%" },
  bar: { position: "absolute", bottom: 0, left: 0, right: 0, padding: space.xs, flexDirection: "row", alignItems: "center", gap: 3 },
  icon: { width: CONTROL, height: CONTROL, alignItems: "center", justifyContent: "center" },
  field: { flex: 1, height: CONTROL, alignItems: "flex-start", justifyContent: "center", paddingLeft: space.xs },
});
