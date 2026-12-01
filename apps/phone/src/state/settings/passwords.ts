import { create } from "zustand";
import { logins, type LoginsState } from "../../platform/logins";
import { settled } from "../pages/store";
import { passwordsOffered, passwordsStillOnPhone } from "../../lib/passwords";
import { useSyncEnabled } from "../sync/hooks";

export const usePasswords = create<{ state: LoginsState | null }>()(() => ({ state: null }));

export const passwordsState = () => usePasswords.getState().state;

export const usePasswordsStillOnPhone = () => usePasswords((s) => passwordsStillOnPhone(s.state));

export async function removePasswordsFromPhone(): Promise<LoginsState | null> {
  const state = await settled(() => logins.removeFromPhone(), null);
  if (state) usePasswords.setState({ state });
  return state;
}

export function usePasswordsOffered() {
  const state = usePasswords((s) => s.state);
  return passwordsOffered(state, useSyncEnabled());
}

export async function refreshPasswords(): Promise<LoginsState | null> {
  const state = await settled(() => logins.state(), null);
  usePasswords.setState({ state });
  return state;
}

let watching: { remove(): void } | null = null;

export function watchPasswords() {
  if (watching) return;
  watching = logins.onChange((state) => usePasswords.setState({ state }));
  void refreshPasswords();
}

export async function setPasswordsFill(on: boolean): Promise<LoginsState | null> {
  const state = await settled(() => logins.setEnabled(on), null);
  if (state) usePasswords.setState({ state });
  return state;
}

export async function openAutoFillSettings() {
  try {
    await logins.openProviderSettings();
  } catch {}
}
