import { useEffect } from "react";
import { AppState, Platform } from "react-native";
import { passwordsCopy, passwordsReadyLine } from "../../lib/passwords";
import { popSettings } from "../../state/settings/nav";
import { openAutoFillSettings, refreshPasswords, setPasswordsFill, usePasswords } from "../../state/settings/passwords";
import { Group, NavRow, SettingsPage, ToggleRow } from "./SettingsKit";

export function PasswordsPage() {
  const state = usePasswords((s) => s.state);
  const platform = Platform.OS === "ios" ? "ios" : "android";
  const copy = passwordsCopy(platform);
  useEffect(() => {
    void refreshPasswords();
    const returns = AppState.addEventListener("change", (next) => {
      if (next === "active") void refreshPasswords();
    });
    return () => returns.remove();
  }, []);
  return (
    <SettingsPage title={copy.title} onBack={popSettings}>
      {state?.supported ? (
        <Group footer={state.providerEnabled ? copy.footerOn : copy.footerOff}>
          {platform === "android" ? (
            <ToggleRow title={copy.autofill} value={state.providerEnabled} detail={passwordsReadyLine(state, platform)} onChange={(on) => void setPasswordsFill(on)} />
          ) : (
            <NavRow title={copy.autofill} value={state.providerEnabled ? copy.on : copy.off} detail={passwordsReadyLine(state)} onPress={() => void openAutoFillSettings()} />
          )}
        </Group>
      ) : null}
    </SettingsPage>
  );
}
