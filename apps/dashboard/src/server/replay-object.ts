export const REPLAY_OBJECT = /^(0|[1-9]\d*)(?:\.json(?:\.gz)?)?$/;

export const isGzip = (bytes: Uint8Array) => bytes.length >= 2 && bytes[0] === 0x1f && bytes[1] === 0x8b;

export type StoredReplayObject = { day: string; name: string };
export type ReplayChunk = StoredReplayObject & { seq: number };
export const REPLAY_LIST_PAGE = 1000;
export const REPLAY_LIST_MAX_PAGES = 4;
const replayNameAge = (name: string) => (name.endsWith(".json.gz") ? 0 : name.endsWith(".json") ? 1 : 2);
const olderReplayObject = (a: StoredReplayObject, b: StoredReplayObject) =>
  a.day < b.day || (a.day === b.day && replayNameAge(a.name) < replayNameAge(b.name));
export function pickReplayChunks(objects: Iterable<StoredReplayObject>): ReplayChunk[] {
  const oldest = new Map<number, StoredReplayObject>();
  for (const object of objects) {
    const match = REPLAY_OBJECT.exec(object.name);
    if (!match) continue;
    const seq = Number(match[1]);
    const held = oldest.get(seq);
    if (!held || olderReplayObject(object, held)) oldest.set(seq, { day: object.day, name: object.name });
  }
  return [...oldest].sort((a, b) => a[0] - b[0]).map(([seq, object]) => ({ seq, ...object }));
}
