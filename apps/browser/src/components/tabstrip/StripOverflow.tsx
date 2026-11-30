import { Animated, Pressable, View, type ViewStyle } from "react-native";
import { switchToTab } from "../../state/browser/actions";
import { useTab } from "../../state/browser/hooks";
import { tabTitle } from "../../state/browser/model";
import { setSidebarUi } from "../../state/sidebar/sidebarUi";
import { noteTabStripEdgePlayingPick, noteTabStripListOpen } from "../../state/telemetry/tabStripCounts";
import { consentToken } from "../../state/telemetry/client";
import { useShortcutHint, withShortcut } from "../../state/commands/commandShortcuts";
import { Button, continuousCorners, space, tabularNums, Text, useHover, useTooltip } from "../ui";
import { useTheme } from "../ui/theme";
import { concentric } from "../ui/tokens";
import { EDGE_PLAYING_BOX, GAP, ITEM_HEIGHT, ITEM_TOP, STRIP_COUNT_BOX, tabRadius } from "./tokens";

const COUNT_HEIGHT = 22;

export function openStripList(windowId: string, from: "count" | "shortcut") {
  noteTabStripListOpen(from, consentToken());
  setSidebarUi({ searchTabs: windowId, hover: null });
}

const countTip = (left: number, right: number) =>
  left && right ? `${left} to the left, ${right} to the right` : left ? `${left} to the left` : `${right} to the right`;

export function StripTabCount({ windowId, hidden, left, right }: { windowId: string; hidden: number; left: number; right: number }) {
  const theme = useTheme();
  const { hovered, hoverProps } = useHover();
  const hint = useShortcutHint("searchTabs");
  const tooltip = useTooltip(hidden ? withShortcut(`${countTip(left, right)}. Show every tab`, hint) : undefined);
  return (
    <Pressable
      {...hoverProps}
      accessibilityRole="button"
      accessibilityLabel={`${hidden} tabs out of view`}
      tooltip={tooltip}
      onPress={() => openStripList(windowId, "count")}
      style={{ width: STRIP_COUNT_BOX, height: ITEM_HEIGHT, marginLeft: GAP, alignItems: "center", justifyContent: "center", opacity: hidden ? 1 : 0 }}
    >
      <View style={[{ minWidth: COUNT_HEIGHT, height: COUNT_HEIGHT, paddingHorizontal: space.xs, alignItems: "center", justifyContent: "center", backgroundColor: hovered ? theme.tabPressed : theme.tabHover }, continuousCorners(concentric(tabRadius(), (ITEM_HEIGHT - COUNT_HEIGHT) / 2))]}>
        <Text size="small" weight="semibold" color={hovered ? theme.textPrimary : theme.textSecondary} style={tabularNums}>
          {hidden > 999 ? "999+" : String(hidden)}
        </Text>
      </View>
    </Pressable>
  );
}

export function StripEdgePlaying({ tabId, side, style }: { tabId: string; side: "left" | "right"; style: Animated.WithAnimatedObject<ViewStyle> }) {
  const theme = useTheme();
  const tab = useTab(tabId);
  const tooltip = tab ? `Playing: ${tabTitle(tab)}` : undefined;
  return (
    <Animated.View pointerEvents="box-none" style={[{ position: "absolute", top: ITEM_TOP + (ITEM_HEIGHT - EDGE_PLAYING_BOX) / 2, width: EDGE_PLAYING_BOX, height: EDGE_PLAYING_BOX, alignItems: "center", justifyContent: "center", backgroundColor: theme.windowTint[0], [side === "left" ? "marginLeft" : "marginRight"]: GAP }, continuousCorners(concentric(tabRadius(), (ITEM_HEIGHT - EDGE_PLAYING_BOX) / 2)), style]}>
      <Button
        variant="icon"
        icon="speaker.wave.2.fill"
        size="s"
        tooltip={tooltip}
        onPress={() => {
          noteTabStripEdgePlayingPick();
          switchToTab(tabId);
        }}
      />
    </Animated.View>
  );
}
