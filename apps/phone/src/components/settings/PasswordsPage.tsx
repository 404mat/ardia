import { useEffect } from "react";
import { AppState, Platform } from "react-native";
import { passwordsCopy, passwordsReadyLine } from "../../lib/passwords";
import { popSettings } from "../../state/settings/nav";
import { openAutoFillSettings, refreshPasswords, setPasswordsFill, usePasswords } from "../../state/settings/passwords";
import { Group, NavRow, SettingsPage, ToggleRow } from "./SettingsKit";

export function PasswordsPage() {
  const state = usePasswords((s) => s.state);
  const copy = passwordsCopy(Platform.OS === "ios" ? "ios" : "android");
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
          {Platform.OS === "ios" ? (
            <ToggleRow title={copy.autofill} value={state.providerEnabled} detail={passwordsReadyLine(state)} onChange={(on) => void setPasswordsFill(on)} />
          ) : (
            <NavRow title={copy.autofill} value={state.providerEnabled ? copy.on : copy.off} detail={passwordsReadyLine(state)} onPress={() => void openAutoFillSettings()} />
          )}
        </Group>
      ) : null}
    </SettingsPage>
  );
}
