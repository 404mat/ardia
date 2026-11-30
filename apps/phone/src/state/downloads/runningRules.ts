import { destinationWords } from "../../lib/sharedWords.ts";
import { fileSizeText } from "../library/libraryText.ts";

export type RunningDownload = {
  id: string;
  fileName: string;
  bytes: number;
  total: number | null;
  fraction: number | null;
  isQueued: boolean;
  isPrivate: boolean | null;
  firstSeen: number;
};

export type ReportedDownload = { id: string; fileName: string; bytes: number; total: number | null; fraction: number | null; isQueued: boolean };

export const DOWNLOAD_INDICATOR_DELAY_MS = 800;

export const DOWNLOADS_IN_PROGRESS = "In progress";

export const DOWNLOADED_FILES = "Downloaded";

export const FAILED_DOWNLOADS = "Failed";

export const DOWNLOAD_CHECK_MS = 1500;

export const KEPT_FAILED_DOWNLOADS = 20;

export const DOWNLOAD_FINISHED = "Download finished";

export const failedDownloadsLabel = (count: number) => (count === 1 ? "1 download failed" : `${count} downloads failed`);

export const FAILED_DETAIL_FALLBACK = "Couldn’t download";

export const removeFailedLabel = (fileName: string) => (fileName ? `Remove ${fileName}` : "Remove Download");

export const retryDownloadLabel = (fileName: string) => (fileName ? `Retry ${fileName}` : "Retry Download");

export type FailedDownload = {
  id: string;
  pageId: string;
  url: string;
  fileName: string;
  reason: string | null;
  isPrivate: boolean;
  retries: boolean;
  seen: boolean;
};

export type DownloadDone = { serial: number; isPrivate: boolean };

export type DownloadSlot =
  | { kind: "none" }
  | { kind: "ring"; rows: readonly RunningDownload[] }
  | { kind: "done"; serial: number; isPrivate: boolean }
  | { kind: "warning"; unseen: readonly FailedDownload[] };

export function downloadSlot(indicatorShown: boolean, running: readonly RunningDownload[], done: DownloadDone | null, failed: readonly FailedDownload[]): DownloadSlot {
  if (indicatorShown && running.length > 0) return { kind: "ring", rows: running };
  const unseen = failed.filter((entry) => !entry.seen);
  if (unseen.length > 0) return { kind: "warning", unseen };
  if (done) return { kind: "done", serial: done.serial, isPrivate: done.isPrivate };
  return { kind: "none" };
}

export function slotLabel(slot: DownloadSlot): string {
  switch (slot.kind) {
    case "ring":
      return indicatorLabel(slot.rows.length, combinedProgress(slot.rows));
    case "done":
      return DOWNLOAD_FINISHED;
    case "warning":
      return failedDownloadsLabel(slot.unseen.length);
    case "none":
      return "";
  }
}

export function slotAnnouncement(slot: DownloadSlot): { key: string; text: string } | null {
  if (slot.kind === "done") return { key: `done:${slot.serial}`, text: DOWNLOAD_FINISHED };
  if (slot.kind === "warning") return { key: `warning:${slot.unseen.map((entry) => entry.id).join(",")}`, text: failedDownloadsLabel(slot.unseen.length) };
  return null;
}

export const DOWNLOAD_HIT_TARGET: Record<"ios" | "android", number> = { ios: 44, android: 48 };

export function indicatorSlop(drawn: number, os: string) {
  const target = os === "ios" ? DOWNLOAD_HIT_TARGET.ios : DOWNLOAD_HIT_TARGET.android;
  const side = Math.max(0, (target - drawn) / 2);
  return { top: side, bottom: side, left: side, right: side };
}

export function downloadHeaders(running: number, failed: number, files: number) {
  const groups = [running, failed, files].filter((count) => count > 0).length;
  return { running: running > 0, failed: failed > 0 && groups > 1, files: files > 0 && groups > 1 };
}

const knownTotal = (total: number | null) => (total !== null && total > 0 ? total : null);

export function rowFraction(row: Pick<RunningDownload, "bytes" | "total" | "fraction">): number | null {
  if (row.fraction !== null) return Math.min(1, Math.max(0, row.fraction));
  const total = knownTotal(row.total);
  return total === null ? null : Math.min(1, Math.max(0, row.bytes / total));
}

export function combinedProgress(rows: readonly Pick<RunningDownload, "bytes" | "total" | "fraction">[]): number | null {
  if (rows.length === 0) return null;
  let bytes = 0;
  let total = 0;
  for (const row of rows) {
    const whole = knownTotal(row.total);
    if (whole === null) return null;
    bytes += Math.min(row.bytes, whole);
    total += whole;
  }
  return total > 0 ? Math.min(1, bytes / total) : null;
}

const percentOf = (fraction: number) => Math.floor(Math.min(1, Math.max(0, fraction)) * 100);

export const SPOKEN_PERCENT_STEP = 10;

export function indicatorLabel(count: number, fraction: number | null): string {
  const parts: string[] = [destinationWords.downloads, `${count} in progress`];
  if (fraction !== null) parts.push(`${Math.floor(percentOf(fraction) / SPOKEN_PERCENT_STEP) * SPOKEN_PERCENT_STEP}%`);
  return parts.join(", ");
}

export function runningDetail(row: Pick<RunningDownload, "bytes" | "total" | "fraction" | "isQueued">): string {
  if (row.isQueued) return "Waiting";
  const fraction = rowFraction(row);
  const total = knownTotal(row.total);
  if (fraction === null || total === null) return row.bytes > 0 ? `${fileSizeText(row.bytes)} so far` : "Downloading…";
  return `${percentOf(fraction)}% · ${fileSizeText(row.bytes)} of ${fileSizeText(total)}`;
}

export const cancelDownloadLabel = (fileName: string) => (fileName ? `Cancel ${fileName}` : "Cancel Download");

export function mergeReported(previous: readonly RunningDownload[], reported: readonly ReportedDownload[], meta: ReadonlyMap<string, { isPrivate: boolean; fileName: string; firstSeen: number }>, now: number): RunningDownload[] {
  const before = new Map(previous.map((row) => [row.id, row]));
  return reported.map((row) => {
    const known = before.get(row.id);
    const started = meta.get(row.id);
    return {
      id: row.id,
      fileName: row.fileName || started?.fileName || known?.fileName || "",
      bytes: row.bytes,
      total: knownTotal(row.total) ?? known?.total ?? null,
      fraction: row.fraction,
      isQueued: row.isQueued,
      isPrivate: started?.isPrivate ?? known?.isPrivate ?? null,
      firstSeen: known?.firstSeen ?? started?.firstSeen ?? now,
    };
  });
}

export function indicatorDue(rows: readonly RunningDownload[], now: number): number | null {
  if (rows.length === 0) return null;
  const earliest = Math.min(...rows.map((row) => row.firstSeen));
  return Math.max(0, earliest + DOWNLOAD_INDICATOR_DELAY_MS - now);
}

export const anyPrivate = (rows: readonly RunningDownload[]) => rows.some((row) => row.isPrivate !== false);
