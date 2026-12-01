import { useEffect } from "react";
import { PlatformColor } from "react-native";
import { Button, Form, HStack, LabeledContent, NavigationLink, Picker, RoundedRectangle, Section, Spacer, Text, VStack, ZStack } from "@expo/ui/swift-ui";
import { accessibilityAddTraits, accessibilityHidden, accessibilityLabel, buttonStyle, font, foregroundStyle, frame, lineLimit, minimumScaleFactor, multilineTextAlignment, navigationBarTitleDisplayMode, navigationTitle, pickerStyle, strokeBorder, tag } from "@expo/ui/swift-ui/modifiers";
import { APP_ICON_COPY, APP_ICON_STYLE_NAMES, appIconAccessibilityLabel, appIconRows, appIconsInStyle, appIconSummary, nameOf, type AppIconStyle } from "../../lib/appIcons";
import { chooseAppIcon, refreshAppIcon, useAppIcon, useAppIconOffered } from "../../state/settings/appIcon";
import { settingsRouteKey } from "../../state/settings/nav";
import { AppIconPreview, appIconLayout, appIconPickerLayout, contentMargins, controlSize, modifierList, neverBounces, settingsChrome, settingsLayout, settingsUIAvailable, space } from "../ui";
import { useShownAppIconStyle } from "./AppIconPage";

const FILL = Number.MAX_SAFE_INTEGER;
const RING_INSET = appIconPickerLayout.ringGap + appIconPickerLayout.ringStroke;
const RING_SIDE = appIconPickerLayout.tile + RING_INSET * 2;
const RING_CORNER = appIconPickerLayout.tile * appIconLayout.corner + RING_INSET;
const RING_INK = PlatformColor("systemBlue");

export function ExpoAppIconLink() {
  const offered = useAppIconOffered();
  const current = useAppIcon((s) => s.current);
  if (!offered) return null;
  return (
    <Section>
      <NavigationLink value={settingsRouteKey({ page: "appIcon" })}>
        <LabeledContent label={APP_ICON_COPY.title}>
          <Text>{appIconSummary(current)}</Text>
        </LabeledContent>
      </NavigationLink>
    </Section>
  );
}

export function ExpoAppIconPage() {
  const offered = useAppIcon((s) => s.offered);
  const current = useAppIcon((s) => s.current);
  const [style, setStyle, styles] = useShownAppIconStyle();
  useEffect(() => {
    void refreshAppIcon();
  }, []);
  return (
    <Form modifiers={modifierList(navigationTitle(APP_ICON_COPY.title), navigationBarTitleDisplayMode("inline"), settingsChrome(), neverBounces(), contentMargins({ edges: "top", length: settingsLayout.expoListTop }))}>
      <Section>
        {styles.length > 1 ? (
          <Picker selection={style} onSelectionChange={(next: AppIconStyle) => setStyle(next)} modifiers={[pickerStyle("segmented")]}>
            {styles.map((choice) => (
              <Text key={choice} modifiers={[tag(choice)]}>
                {APP_ICON_STYLE_NAMES[choice]}
              </Text>
            ))}
          </Picker>
        ) : null}
        <VStack spacing={space.m}>
          {appIconRows(appIconsInStyle(offered, style), appIconPickerLayout.perRow).map((row) => (
            <HStack key={row.join()} spacing={0}>
              {row.map((id) => (
                <IconChoice key={id} id={id} selected={id === current} />
              ))}
              {Array.from({ length: appIconPickerLayout.perRow - row.length }, (_, index) => (
                <Spacer key={`gap${index}`} modifiers={[frame({ maxWidth: FILL })]} />
              ))}
            </HStack>
          ))}
        </VStack>
      </Section>
    </Form>
  );
}

function IconChoice({ id, selected }: { id: string; selected: boolean }) {
  return (
    <Button
      onPress={() => chooseAppIcon(id)}
      modifiers={[buttonStyle("plain"), frame({ maxWidth: FILL, minHeight: controlSize.hitTarget }), accessibilityLabel(appIconAccessibilityLabel(id)), accessibilityAddTraits(selected ? ["isButton", "isSelected"] : ["isButton"])]}
    >
      <VStack spacing={space.xs}>
        <ZStack modifiers={[frame({ width: RING_SIDE, height: RING_SIDE })]}>
          {selected ? <RoundedRectangle cornerRadius={RING_CORNER} modifiers={[strokeBorder({ content: RING_INK, style: { lineWidth: appIconPickerLayout.ringStroke } }), accessibilityHidden(true)]} /> : null}
          {settingsUIAvailable() ? <AppIconPreview side={appIconPickerLayout.tile} icon={id} /> : null}
        </ZStack>
        <Text modifiers={[font({ textStyle: "footnote", weight: selected ? "semibold" : "regular" }), foregroundStyle({ type: "hierarchical", style: "primary" }), lineLimit(2), minimumScaleFactor(0.8), multilineTextAlignment("center"), accessibilityHidden(true)]}>{nameOf(id)}</Text>
      </VStack>
    </Button>
  );
}
