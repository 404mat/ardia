import { useCallback, useRef, type Ref } from "react";
import { Platform, type AccessibilityActionEvent, type ViewInstance } from "react-native";
import { Pressable, type PressableEvent, type PressableProps } from "react-native-gesture-handler";

export type GesturePressableProps = Omit<PressableProps, "ref"> & { ref?: Ref<ViewInstance> };

const ACTIVATE = "activate";

export function pressAtCenter(pageX: number, pageY: number, width: number, height: number): PressableEvent {
  const touch = { identifier: 0, locationX: width / 2, locationY: height / 2, pageX: pageX + width / 2, pageY: pageY + height / 2, target: 0, timestamp: 0 };
  return { nativeEvent: { ...touch, changedTouches: [], touches: [] } };
}

export function answersActivate(props: Pick<PressableProps, "onPress" | "accessibilityActions">, os: string = Platform.OS) {
  return os === "android" && props.onPress != null && !props.accessibilityActions?.some((action) => action.name === ACTIVATE);
}

export function GesturePressable({ ref, accessibilityActions, onAccessibilityAction, ...props }: GesturePressableProps) {
  const view = useRef<ViewInstance | null>(null);
  const keepView = useCallback(
    (node: ViewInstance | null) => {
      view.current = node;
      if (typeof ref === "function") ref(node);
      else if (ref) ref.current = node;
    },
    [ref],
  );
  const { onPress, disabled } = props;
  if (!onPress || !answersActivate({ onPress, accessibilityActions })) {
    return <Pressable ref={ref} accessibilityActions={accessibilityActions} onAccessibilityAction={onAccessibilityAction} {...props} />;
  }
  const activate = () => {
    if (disabled) return;
    const target = view.current;
    if (!target) return onPress(pressAtCenter(0, 0, 0, 0));
    target.measure((_x, _y, width, height, pageX, pageY) => onPress(pressAtCenter(pageX, pageY, width, height)));
  };
  const onAction = (event: AccessibilityActionEvent) => (event.nativeEvent.actionName === ACTIVATE ? activate() : onAccessibilityAction?.(event));
  return <Pressable ref={keepView} accessibilityActions={[...(accessibilityActions ?? []), { name: ACTIVATE }]} onAccessibilityAction={onAction} {...props} />;
}
