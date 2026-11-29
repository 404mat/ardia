import { StyleSheet, View } from "react-native";
import { useSidebarSide } from "../../state/browser/hooks";
import { useOnboarding } from "../../state/onboarding/onboarding";
import { updateSettings } from "../../state/settings/actions";
import { resetSidebarWidth } from "../../state/sidebar/actions";
import { sidebarResizeEnabled } from "./resizeDrag";
import { useResizeDrag } from "./useResizeDrag";
import { setLiveSidebarWidth, useSidebarUi } from "../../state/sidebar/sidebarUi";
import { noteSidebarResize } from "../../state/telemetry/sidebarResizeCounts";
import { SIDEBAR_MIN_WIDTH, SIDEBAR_RESIZE_HANDLE } from "./tokens";
import { keptSidebarWidth, useShownSidebarWidth, useSidebarWidthLimit } from "../../state/sidebar/shownWidth";

const HALF = SIDEBAR_RESIZE_HANDLE.width / 2;

const useResizeEnabled = (windowId: string) => useOnboarding((s) => sidebarResizeEnabled(windowId, s.windowId));

export function OnboardingAwareResizeHandle({ windowId }: { windowId: string }) {
  return useResizeEnabled(windowId) ? <ResizeHandle windowId={windowId} /> : null;
}

export function ResizeDragCursor({ windowId }: { windowId: string }) {
  const enabled = useResizeEnabled(windowId);
  const dragging = useSidebarUi((u) => u.dragWidth[windowId] !== undefined);
  return enabled && dragging ? <View pointerEvents="none" style={[StyleSheet.absoluteFill, { cursor: "col-resize" }]} /> : null;
}

export function ResizeHandle({ windowId }: { windowId: string }) {
  const right = useSidebarSide(windowId) === "right";
  const shown = useShownSidebarWidth(windowId);
  const limit = useSidebarWidthLimit(windowId);
  const handlers = useResizeDrag({
    min: SIDEBAR_MIN_WIDTH,
    max: limit,
    direction: right ? -1 : 1,
    saved: () => shown,
    pointerFromEdge: (e) => e.nativeEvent.locationX - HALF,
    onLive: (w) => setLiveSidebarWidth(windowId, w),
    onCommit: (w, dragged) => {
      if (dragged) noteSidebarResize();
      updateSettings({ sidebarWidth: keptSidebarWidth(w, limit) });
    },
  });
  return (
    <View
      {...handlers}
      onDoubleClick={resetSidebarWidth}
      style={{ position: "absolute", top: SIDEBAR_RESIZE_HANDLE.top, bottom: 0, [right ? "left" : "right"]: -HALF, width: SIDEBAR_RESIZE_HANDLE.width, cursor: "col-resize" }}
    />
  );
}
