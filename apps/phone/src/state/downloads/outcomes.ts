import { create } from "zustand";
import { useRunningDownloads } from "./running.ts";
import { DOWNLOAD_CHECK_MS, KEPT_FAILED_DOWNLOADS, type DownloadDone, type FailedDownload } from "./runningRules.ts";

export const useDownloadOutcomes = create<{ failed: FailedDownload[]; done: DownloadDone | null }>()(() => ({ failed: [], done: null }));

let doneTimer: ReturnType<typeof setTimeout> | null = null;
let serial = 0;
let batchFailed = false;
let batchPrivate = false;

const nothingRuns = () => useRunningDownloads.getState().running.length === 0;

type LinkKey = Pick<FailedDownload, "url" | "fileName" | "isPrivate">;

const sameLink = (a: LinkKey, b: LinkKey) => a.url === b.url && a.fileName === b.fileName && a.isPrivate === b.isPrivate;

const hasUnseenFailure = () => useDownloadOutcomes.getState().failed.some((entry) => !entry.seen);

function clearDone() {
  if (doneTimer) clearTimeout(doneTimer);
  doneTimer = null;
  if (useDownloadOutcomes.getState().done) useDownloadOutcomes.setState({ done: null });
}

function showDone(isPrivate: boolean) {
  if (doneTimer) clearTimeout(doneTimer);
  serial += 1;
  useDownloadOutcomes.setState({ done: { serial, isPrivate } });
  doneTimer = setTimeout(() => {
    doneTimer = null;
    useDownloadOutcomes.setState({ done: null });
  }, DOWNLOAD_CHECK_MS);
}

function endBatchIfIdle() {
  if (!nothingRuns()) return false;
  batchFailed = false;
  batchPrivate = false;
  return true;
}

export function noteDownloadSucceeded(isPrivate: boolean) {
  batchPrivate = batchPrivate || isPrivate;
  const failedAlongside = batchFailed;
  const anyPrivate = batchPrivate;
  if (!endBatchIfIdle()) return;
  if (!failedAlongside && !hasUnseenFailure()) showDone(anyPrivate);
}

export function noteDownloadFailed(entry: FailedDownload) {
  batchFailed = true;
  clearDone();
  const kept = useDownloadOutcomes.getState().failed.filter((shown) => shown.id !== entry.id && !sameLink(shown, entry));
  useDownloadOutcomes.setState({ failed: [entry, ...kept].slice(0, KEPT_FAILED_DOWNLOADS) });
  endBatchIfIdle();
}

export function noteDownloadStopped() {
  endBatchIfIdle();
}

export function markFailuresSeen() {
  const { failed } = useDownloadOutcomes.getState();
  if (!failed.some((entry) => !entry.seen)) return;
  useDownloadOutcomes.setState({ failed: failed.map((entry) => (entry.seen ? entry : { ...entry, seen: true })) });
}

export function forgetFailedDownload(id: string) {
  const { failed } = useDownloadOutcomes.getState();
  if (!failed.some((entry) => entry.id === id)) return;
  useDownloadOutcomes.setState({ failed: failed.filter((entry) => entry.id !== id) });
}

export function forgetFailuresOfLink(link: LinkKey) {
  const { failed } = useDownloadOutcomes.getState();
  const kept = failed.filter((entry) => !sameLink(entry, link));
  if (kept.length !== failed.length) useDownloadOutcomes.setState({ failed: kept });
}

export function forgetPrivateFailures() {
  const { failed, done } = useDownloadOutcomes.getState();
  const kept = failed.filter((entry) => !entry.isPrivate);
  if (kept.length !== failed.length) useDownloadOutcomes.setState({ failed: kept });
  if (done?.isPrivate) clearDone();
}

export function forgetDownloadOutcomes() {
  if (doneTimer) clearTimeout(doneTimer);
  doneTimer = null;
  batchFailed = false;
  batchPrivate = false;
  useDownloadOutcomes.setState({ failed: [], done: null });
}
