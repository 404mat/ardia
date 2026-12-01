import { create } from "zustand";
import { logins, type LoginsState } from "../../platform/logins";
import { settled } from "../pages/store";
import { passwordsLeftAfterStop, passwordsLeftByStopAfter, passwordsOffered, passwordsStillOnPhone } from "../../lib/passwords";
import { useSyncEnabled } from "../sync/hooks";

export const usePasswords = create<{ state: LoginsState | null; leftByStop: boolean }>()(() => ({ state: null, leftByStop: false }));

export const usePasswordsStillOnPhone = () => usePasswords((s) => passwordsStillOnPhone(s.state, s.leftByStop));

export async function noteStopSyncing(removed: unknown) {
  usePasswords.setState({ leftByStop: passwordsLeftAfterStop(removed) });
  await refreshPasswords();
}

export async function removePasswordsFromPhone() {
  const state = await settled(() => logins.removeFromPhone(), null);
  if (state) usePasswords.setState({ state, leftByStop: false });
  return state;
}

export const passwordsState = () => usePasswords.getState().state;

export function usePasswordsOffered() {
  const state = usePasswords((s) => s.state);
  return passwordsOffered(state, useSyncEnabled());
}

export async function refreshPasswords(): Promise<LoginsState | null> {
  const state = await settled(() => logins.state(), null);
  usePasswords.setState((s) => ({ state, leftByStop: passwordsLeftByStopAfter(s.leftByStop, state) }));
  return state;
}

let watching: { remove(): void } | null = null;

export function watchPasswords() {
  if (watching) return;
  watching = logins.onChange((state) => usePasswords.setState((s) => ({ state, leftByStop: passwordsLeftByStopAfter(s.leftByStop, state) })));
  void refreshPasswords();
}

export async function openAutoFillSettings() {
  try {
    await logins.openProviderSettings();
  } catch {}
}
