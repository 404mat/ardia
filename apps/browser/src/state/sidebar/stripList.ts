export type ListSection = { kind: "playing" | "recent" | "all"; ids: string[] };

export const RECENT_ROWS = 5;

export function stripListSections(genius: boolean, order: readonly string[], playing: ReadonlySet<string>, lastActive: (id: string) => number, activeId: string): ListSection[] {
  const all: ListSection = { kind: "all", ids: [...order] };
  if (!genius) return [all];
  const nowPlaying = order.filter((id) => playing.has(id));
  const recent = order
    .filter((id) => id !== activeId && !playing.has(id))
    .sort((a, b) => lastActive(b) - lastActive(a))
    .slice(0, RECENT_ROWS);
  return [
    ...(nowPlaying.length ? [{ kind: "playing" as const, ids: nowPlaying }] : []),
    ...(recent.length ? [{ kind: "recent" as const, ids: recent }] : []),
    all,
  ];
}
