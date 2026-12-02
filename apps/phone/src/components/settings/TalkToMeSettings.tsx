import { useEffect, useState } from "react";
import { ActivityIndicator, StyleSheet, Text, View } from "react-native";
import { actionWords } from "../../lib/sharedWords";
import { talkToMeFooter, talkToMeSize, talkToMeSpeedLabel } from "../../state/browseForMe/copy";
import { cancelTalkToMeVoice, downloadTalkToMeVoice, refreshTalkToMe, removeTalkToMeVoice, sampleTalkToMeVoice, setTalkToMeOn, setTalkToMeSpeed, useTalkToMeState } from "../../state/browseForMe/talkToMe";
import type { TalkToMeDownload } from "../../platform/browseForMe";
import { ConfirmDialog, font, space, useTheme } from "../ui";
import { ButtonRow, Group, NavRow, PickerRow, ToggleRow, ValueRow } from "./SettingsKit";

export function TalkToMeSettings() {
  const state = useTalkToMeState();
  const [confirmsRemoval, setConfirmsRemoval] = useState(false);
  useEffect(() => {
    void refreshTalkToMe();
  }, []);
  if (!state) return null;
  const download = state.download;
  const ready = download.kind === "ready";
  return (
    <>
      <Group footer={talkToMeFooter(state.on, download.kind === "absent" ? download.bytes : null)}>
        <ToggleRow title="Talk to Me" value={state.on} divider={state.on && !ready} onChange={(on) => void setTalkToMeOn(on)} />
        {state.on ? <DownloadRows download={download} /> : null}
      </Group>
      {state.on && ready ? (
        <>
          <Group>
            <PickerRow
              title="Speed"
              options={state.speeds.map((speed) => ({ id: String(speed), title: talkToMeSpeedLabel(speed) }))}
              selected={String(state.speed)}
              onSelect={(speed) => void setTalkToMeSpeed(Number(speed))}
            />
          </Group>
          <Group header="Voice" footer="Tap a voice to hear it.">
            {state.voices.map((voice, index) => (
              <NavRow
                key={voice.name}
                title={voice.name}
                detail={voice.accent}
                chevron={false}
                value={state.sampling === voice.name ? "Playing" : state.voice === voice.name ? "Chosen" : undefined}
                valueActs={state.voice === voice.name}
                divider={index < state.voices.length - 1}
                onPress={() => void sampleTalkToMeVoice(voice.name)}
              />
            ))}
          </Group>
          <Group>
            {download.kind === "ready" ? <ValueRow title="Voice Download" value={talkToMeSize(download.bytes)} divider /> : null}
            <ButtonRow title="Remove Voice Download" destructive onPress={() => setConfirmsRemoval(true)} />
          </Group>
        </>
      ) : null}
      {confirmsRemoval ? (
        <ConfirmDialog
          confirmation={{ title: "Remove the Voice Download?", message: "Talk to Me turns off. You can download the voice again any time.", action: "Remove", run: () => void removeTalkToMeVoice() }}
          onClose={() => setConfirmsRemoval(false)}
        />
      ) : null}
    </>
  );
}

function DownloadRows({ download }: { download: TalkToMeDownload }) {
  const theme = useTheme();
  switch (download.kind) {
    case "checking":
      return (
        <View accessible accessibilityLabel="Checking for the voice" style={styles.row}>
          <ActivityIndicator color={theme.secondaryLabel} />
          <Text style={[font.body, { color: theme.secondaryLabel }]}>Checking for the voice</Text>
        </View>
      );
    case "absent":
      return <ButtonRow title={`Download Voice (${talkToMeSize(download.bytes)})`} onPress={() => void downloadTalkToMeVoice()} />;
    case "downloading": {
      const percent = `${Math.round(download.fraction * 100)}%`;
      return (
        <>
          <View accessible accessibilityLabel="Downloading Voice" accessibilityValue={{ text: percent }} style={styles.progress}>
            <View style={styles.progressLine}>
              <Text style={[font.body, styles.fill, { color: theme.label }]}>Downloading Voice</Text>
              <Text style={[font.body, styles.digits, { color: theme.secondaryLabel }]}>{percent}</Text>
            </View>
            <View style={[styles.track, { backgroundColor: theme.tertiaryFill }]}>
              <View style={[styles.bar, { backgroundColor: theme.formAccent, width: `${Math.min(100, Math.max(0, download.fraction * 100))}%` }]} />
            </View>
          </View>
          <ButtonRow title="Cancel Download" onPress={() => void cancelTalkToMeVoice()} />
        </>
      );
    }
    case "failed":
      return (
        <>
          <View accessible accessibilityLiveRegion="polite" style={styles.progress}>
            <Text style={[font.body, { color: theme.destructive }]}>{download.message}</Text>
          </View>
          <ButtonRow title={actionWords.tryAgain} onPress={() => void downloadTalkToMeVoice()} />
        </>
      );
    case "ready":
      return null;
  }
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", gap: space.s, minHeight: 44, paddingHorizontal: space.l, paddingVertical: space.s },
  progress: { gap: space.s, paddingHorizontal: space.l, paddingVertical: space.m },
  progressLine: { flexDirection: "row", alignItems: "center" },
  fill: { flex: 1 },
  digits: { fontVariant: ["tabular-nums"] },
  track: { height: 4, borderRadius: 2, overflow: "hidden" },
  bar: { height: 4, borderRadius: 2 },
});
