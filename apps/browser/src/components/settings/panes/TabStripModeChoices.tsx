import { Box } from "../../ui";
import { Anchor, FormField } from "../Form";
import { PictureChoice } from "../PictureChoice";
import { setting } from "../settingsIndex";
import { TabStripModePreview } from "../StripModePreviews";
import { useSettings } from "../../../state/browser/hooks";
import { chooseTabStripMode } from "../../../state/settings/actions";
import { useShortcutHint } from "../../../state/commands/commandShortcuts";
import type { Settings } from "../../../state/settings/settings";

type StripModeChoice = { value: Settings["tabStripMode"]; title: string; caption: string };

const stripModes = (listKeys: string | undefined): StripModeChoice[] => [
  { value: "simple", title: "Simple", caption: `Every tab gets one width and keeps its title. A count beside + opens every tab${listKeys ? ` (${listKeys})` : ""}.` },
  { value: "genius", title: "Genius", caption: "Simple, plus: tabs open beside their source, and sleeping tabs fold to icons." },
];

const CLASSIC_STRIP: StripModeChoice = { value: "classic", title: "Classic", caption: "The selected tab stays wider, and other tabs shrink to icons as the row fills." };

export function TabStripModeChoices() {
  const mode = useSettings((s) => s.tabStripMode);
  const listKeys = useShortcutHint("searchTabs");
  const choices = mode === "classic" ? [...stripModes(listKeys), CLASSIC_STRIP] : stripModes(listKeys);
  return (
    <Anchor id="tabs.tabStripMode" shape="card">
      <FormField label={setting("tabs.tabStripMode").title}>
        <Box row gap="xl" accessibilityRole="radiogroup">
          {choices.map((c) => (
            <PictureChoice key={c.value} title={c.title} caption={c.caption} selected={mode === c.value} onPress={() => mode !== c.value && chooseTabStripMode(c.value)} size="l">
              <TabStripModePreview mode={c.value} />
            </PictureChoice>
          ))}
        </Box>
      </FormField>
    </Anchor>
  );
}
