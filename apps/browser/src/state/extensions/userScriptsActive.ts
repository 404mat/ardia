import { create } from "zustand";

export const useUserScriptsActive = create<{ active: boolean; profiles: string[] }>()(() => ({ active: false, profiles: [] }));

export function noteUserScriptsLoaded(engine: string, loaded: boolean) {
  const { profiles } = useUserScriptsActive.getState();
  const next = loaded ? (profiles.includes(engine) ? profiles : [...profiles, engine]) : profiles.filter((p) => p !== engine);
  if (next.length !== profiles.length) useUserScriptsActive.setState({ active: next.length > 0, profiles: next });
}
