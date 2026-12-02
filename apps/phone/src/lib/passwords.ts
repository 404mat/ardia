export type PasswordsState = { supported: boolean; providerEnabled: boolean; count: number; leftOnPhone?: boolean };

export const PASSWORDS_MIRRORED_BUCKETS = ["0", "1-10", "11-100", "101-1000", "1000+"] as const;

export type PasswordsMirroredBucket = (typeof PASSWORDS_MIRRORED_BUCKETS)[number];

export function passwordsMirroredBucket(count: number): PasswordsMirroredBucket {
  if (!Number.isFinite(count) || count < 1) return "0";
  if (count <= 10) return "1-10";
  if (count <= 100) return "11-100";
  if (count <= 1000) return "101-1000";
  return "1000+";
}

export const passwordsOffered = (state: PasswordsState | null, syncEnabled: boolean) => syncEnabled && state?.supported === true;

export type PasswordsCopy = { title: string; autofill: string; on: string; off: string; footerOff: string; footerOn: string };

export function passwordsCopy(platform: "android" | "ios"): PasswordsCopy {
  const common = { title: "Passwords", autofill: "AutoFill Passwords", on: "On", off: "Off" };
  return platform === "ios"
    ? { ...common, footerOff: "Turn on Ardia in Settings › General › AutoFill & Passwords to fill passwords from your Mac in Ardia, Safari and other apps. Passwords from every profile you sync become fillable on this iPhone.", footerOn: "Passwords from every profile you sync fill in Ardia, Safari and other apps on this iPhone after Face ID or your passcode." }
    : { ...common, footerOff: "Choose Ardia as your Autofill service to fill passwords from your Mac in Ardia and other apps.", footerOn: "Passwords from your Mac fill in Ardia and other apps after your fingerprint, face or screen lock." };
}

export const passwordsLeftAfterStop = (removed: unknown) => removed === false;

export const passwordsLeftByStopAfter = (leftByStop: boolean, state: PasswordsState | null) => leftByStop && state?.leftOnPhone !== false;

export const passwordsAfterRefresh = <State extends PasswordsState>(previous: { state: State | null; leftByStop: boolean }, read: State | null) =>
  read ? { state: read, leftByStop: passwordsLeftByStopAfter(previous.leftByStop, read) } : previous;

export const passwordsStillOnPhone = (state: PasswordsState | null, leftByStop: boolean) => leftByStop || state?.leftOnPhone === true;

export type PasswordsLeftCopy = { title: string; footer: string; action: string };

export function passwordsLeftCopy(platform: "android" | "ios"): PasswordsLeftCopy {
  return platform === "ios"
    ? { title: "Passwords Are Still on This iPhone", footer: "Ardia couldn’t remove your Mac’s passwords from this iPhone. Try again to remove them.", action: "Remove Passwords" }
    : { title: "Passwords Are Still on This Phone", footer: "Ardia couldn’t remove your Mac’s passwords from this phone. Try again to remove them.", action: "Remove Passwords" };
}

export function passwordsReadyLine(state: PasswordsState): string {
  if (!state.providerEnabled) return "Turn on AutoFill to use passwords from your Mac.";
  if (state.count === 0) return "No passwords from your Mac yet.";
  return state.count === 1 ? "1 password from your Mac is ready." : `${state.count.toLocaleString("en-US")} passwords from your Mac are ready.`;
}

export const passwordsTelemetry = (state: PasswordsState | null, syncEnabled: boolean) =>
  syncEnabled && state?.supported ? { passwords_mirrored_bucket: passwordsMirroredBucket(state.providerEnabled ? state.count : 0), autofill_provider_enabled: state.providerEnabled } : {};
