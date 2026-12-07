export const BULLET = "•";

export function masked(secret: string): string {
  return BULLET.repeat(secret.length);
}

export function maskedEdit(secret: string, shown: string): string {
  let kept = 0;
  while (kept < shown.length && shown[kept] === BULLET) kept++;
  const typed = shown.slice(kept).split(BULLET).join("");
  return secret.slice(0, Math.min(kept, secret.length)) + typed;
}

export function hostLabel(url: string | null | undefined): string {
  const match = /^https?:\/\/(?:[^@/?#]*@)?([^/:?#]+)/i.exec(url ?? "");
  return match ? match[1].toLowerCase() : "";
}

export function syncLabel(lastSyncAt: number | null, pending: number, now: number): string {
  if (pending > 0) return `${pending} change${pending === 1 ? "" : "s"} waiting to sync`;
  if (lastSyncAt === null) return "Not synced yet";
  const minutes = Math.floor((now - lastSyncAt) / 60_000);
  return minutes < 1 ? "Synced just now" : `Synced ${minutes} min ago`;
}
