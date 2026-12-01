import { requireOptionalNativeModule } from "expo-modules-core";
import type { Subscription } from "./pageTypes";

export type LoginsState = { supported: boolean; providerEnabled: boolean; count: number; leftOnPhone: boolean };

type LoginsNative = {
  state(): Promise<LoginsState>;
  removeFromPhone?(): Promise<LoginsState>;
  openProviderSettings(): Promise<void>;
  addListener(eventName: "onLoginsChange", listener: (state: LoginsState) => void): Subscription;
};

const UNSUPPORTED: LoginsState = { supported: false, providerEnabled: false, count: 0, leftOnPhone: false };

const native = requireOptionalNativeModule<LoginsNative>("ArdiaLogins");

const count = (value: unknown) => (typeof value === "number" && Number.isSafeInteger(value) && value > 0 ? value : 0);

export function loginsStateOf(raw: unknown): LoginsState {
  if (!raw || typeof raw !== "object") return UNSUPPORTED;
  const { supported, providerEnabled, count: total, leftOnPhone } = raw as Partial<Record<keyof LoginsState, unknown>>;
  if (supported !== true) return UNSUPPORTED;
  return { supported: true, providerEnabled: providerEnabled === true, count: count(total), leftOnPhone: leftOnPhone === true };
}

export const logins = {
  state: async (): Promise<LoginsState> => (native ? loginsStateOf(await native.state()) : UNSUPPORTED),
  removeFromPhone: async (): Promise<LoginsState> => (native?.removeFromPhone ? loginsStateOf(await native.removeFromPhone()) : UNSUPPORTED),
  openProviderSettings: async (): Promise<void> => {
    if (native) await native.openProviderSettings();
  },
  onChange: (listener: (state: LoginsState) => void): Subscription => (native ? native.addListener("onLoginsChange", (raw) => listener(loginsStateOf(raw))) : { remove: () => undefined }),
};
