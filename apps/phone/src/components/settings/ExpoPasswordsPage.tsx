import { AppState, PlatformColor } from "react-native";
import { Button, Form, HStack, Image, Section, Spacer, Text, Toggle } from "@expo/ui/swift-ui";
import { font, foregroundStyle, navigationBarTitleDisplayMode, navigationTitle, tint } from "@expo/ui/swift-ui/modifiers";
import { neverSavedLine, passwordsCopy, passwordsReadyLine } from "../../lib/passwords";
import { clearNeverSavedSites, openSavedPasswords, refreshPasswords, setPasswordsFill, setPasswordsOfferToSave, usePasswords } from "../../state/settings/passwords";
import { contentMargins, modifierList, neverBounces, settingsChrome, settingsLayout, settingsSwitchStyle } from "../ui";
import { ExpoRowText } from "./ExpoRowLabel";
import { useWhenOpened } from "./settingsOpened";

const COPY = passwordsCopy("ios");

export function ExpoPasswordsPage() {
  const state = usePasswords((s) => s.state);
  useWhenOpened(() => {
    void refreshPasswords();
    const returns = AppState.addEventListener("change", (next) => {
      if (next === "active") void refreshPasswords();
    });
    return () => returns.remove();
  }, []);
  return (
    <Form modifiers={modifierList(navigationTitle(COPY.title), navigationBarTitleDisplayMode("inline"), tint(PlatformColor("systemBlue")), settingsChrome(), neverBounces(), contentMargins({ edges: "top", length: settingsLayout.expoListTop }))}>
      {state?.supported ? (
        <Section footer={<Text>{state.providerEnabled ? COPY.footerOn : COPY.footerOff}</Text>}>
          <Toggle isOn={state.providerEnabled} onIsOnChange={(on) => void setPasswordsFill(on)} modifiers={modifierList(settingsSwitchStyle())}>
            <ExpoRowText title={COPY.autofill} description={passwordsReadyLine(state)} />
          </Toggle>
        </Section>
      ) : null}
      {state?.supported && state.providerEnabled && state.count > 0 ? (
        <Section>
          <Button onPress={() => void openSavedPasswords()} modifiers={[tint("primary")]}>
            <HStack>
              <Text>{COPY.savedPasswords}</Text>
              <Spacer />
              <Text modifiers={[foregroundStyle({ type: "hierarchical", style: "secondary" })]}>{state.count.toLocaleString("en-US")}</Text>
              <Image systemName="chevron.right" modifiers={[font({ textStyle: "footnote", weight: "semibold" }), foregroundStyle({ type: "hierarchical", style: "tertiary" })]} />
            </HStack>
          </Button>
        </Section>
      ) : null}
      {state?.supported && state.providerEnabled ? (
        <Section footer={<Text>{[COPY.offerToSaveFooter, neverSavedLine(state.neverSaved)].filter(Boolean).join(" ")}</Text>}>
          <Toggle isOn={state.offersToSave === true} onIsOnChange={(on) => void setPasswordsOfferToSave(on)} modifiers={modifierList(settingsSwitchStyle())}>
            <ExpoRowText title={COPY.offerToSave} />
          </Toggle>
          {state.neverSaved ? <Button label={COPY.clearNeverSaved} onPress={() => void clearNeverSavedSites()} /> : null}
        </Section>
      ) : null}
    </Form>
  );
}
