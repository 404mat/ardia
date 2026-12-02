import { create } from "zustand";
import { logins, type LoginsState } from "../../platform/logins";
import { settled } from "../pages/store";
import { latestWins, passwordsOffered, passwordsStillOnPhone } from "../../lib/passwords";
import { useSyncEnabled } from "../sync/hooks";

export const usePasswords = create<{ state: LoginsState | null }>()(() => ({ state: null }));

const writes = latestWins<LoginsState>((state) => usePasswords.setState({ state }));

export const passwordsState = () => usePasswords.getState().state;

export const usePasswordsStillOnPhone = () => usePasswords((s) => passwordsStillOnPhone(s.state));

export async function removePasswordsFromPhone(): Promise<LoginsState | null> {
  const state = await settled(() => logins.removeFromPhone(), null);
  if (state) writes.pushed(state);
  return state;
}

export function usePasswordsOffered() {
  const state = usePasswords((s) => s.state);
  return passwordsOffered(state, useSyncEnabled());
}

export async function refreshPasswords(): Promise<LoginsState | null> {
  return writes.read(() => settled(() => logins.state(), null));
}

let watching: { remove(): void } | null = null;

export function watchPasswords() {
  if (watching) return;
  watching = logins.onChange((state) => writes.pushed(state));
  void refreshPasswords();
}

export async function setPasswordsFill(on: boolean): Promise<LoginsState | null> {
  const state = await settled(() => logins.setEnabled(on), null);
  if (state) writes.pushed(state);
  return state;
}

export async function openAutoFillSettings() {
  try {
    await logins.openProviderSettings();
  } catch {}
}
