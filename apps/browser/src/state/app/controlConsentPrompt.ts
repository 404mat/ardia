import { confirm } from "../../platform/dialogs";
import { useBrowser } from "../browser/store";
import { noteControlConsent } from "../telemetry/cliCounts";
import { consentToken } from "../telemetry/client";
import { onControlConsentOutcome, takeLegacyControlConsent, type ControlConsentKey } from "./controlConsent";

const WHAT: Record<ControlConsentKey, string> = {
  cliControl: "let programs read and act in your signed-in pages with the ardia command",
  allowJavaScriptFromAppleEvents: "let AppleScript run JavaScript in your pages",
};

const joined = (parts: string[]) => (parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}` : parts[0]!);

export function legacyControlConsentMessage(keys: readonly ControlConsentKey[]) {
  return `Ardia's saved settings ${joined(keys.map((key) => WHAT[key]))}, but Ardia can't confirm you turned this on. It stays off unless you keep it.`;
}

let following = false;

export function followControlConsentOutcomes() {
  if (following) return;
  following = true;
  onControlConsentOutcome((outcome) => noteControlConsent(outcome));
}

export async function confirmLegacyControlConsent(windowId?: string) {
  followControlConsentOutcomes();
  const keys = takeLegacyControlConsent();
  if (!keys.length) return;
  const consent = consentToken();
  noteControlConsent("legacy_prompts", consent);
  const answer = await confirm({
    title: keys.length > 1 ? "Keep these permissions on?" : keys[0] === "cliControl" ? "Keep program control on?" : "Keep JavaScript from Apple Events on?",
    message: legacyControlConsentMessage(keys),
    confirmTitle: "Keep On",
    cancelTitle: "Turn Off",
    windowId,
  }).catch(() => null);
  if (!answer || answer.unshown || answer.unavailable) return;
  noteControlConsent(answer.confirmed ? "legacy_kept" : "legacy_declined", consent);
  useBrowser.getState().updateSettings(Object.fromEntries(keys.map((key) => [key, answer.confirmed])), { control: "user" });
}
