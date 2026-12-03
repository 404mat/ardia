import { useMemo, useState, type ReactNode } from "react";
import { ScrollView, StyleSheet, useWindowDimensions } from "react-native";
import { Gesture, GestureDetector } from "react-native-gesture-handler";
import { useMenuTitle } from "../../state/page/hooks";
import { useTab } from "../../state/tabs/hooks";

const WEB_ADDRESS = /^https?:\/\//i;

export const menuAddress = (url: string | null | undefined, title: string): string => (url && WEB_ADDRESS.test(url) ? url : title);

export function useMenuAddress(tabId: string): string {
  const title = useMenuTitle(tabId);
  const url = useTab(tabId)?.url;
  return menuAddress(url, title);
}

export function AddressScroll({ lineHeight, lines, children }: { lineHeight: number; lines: number; children: ReactNode }) {
  const { fontScale } = useWindowDimensions();
  const maxHeight = Math.ceil(lineHeight * Math.max(1, fontScale) * lines);
  const [overflows, setOverflows] = useState(false);
  const scrollsAddress = useMemo(() => Gesture.Native().disallowInterruption(true).enabled(overflows), [overflows]);
  return (
    <GestureDetector gesture={scrollsAddress}>
      <ScrollView
        style={[styles.scroll, { maxHeight }]}
        contentContainerStyle={styles.content}
        scrollEnabled={overflows}
        nestedScrollEnabled
        bounces={false}
        overScrollMode="never"
        showsVerticalScrollIndicator={overflows}
        onContentSizeChange={(_, height) => setOverflows(height > maxHeight + 1)}
      >
        {children}
      </ScrollView>
    </GestureDetector>
  );
}

const styles = StyleSheet.create({
  scroll: { flexGrow: 0 },
  content: { flexGrow: 1, justifyContent: "center" },
});
