import type { SqlDatabase } from "../../lib/sqlDatabase.ts";
import { isSyncableUrl } from "../tabs/tabModels.ts";
import {
  countVisits,
  deleteVisitsBefore,
  deleteVisitsEverywhere,
  deleteVisitsFor,
  deleteVisitsSince,
  distinctVisitUrls,
  insertVisit,
  maxVisitId,
  newestVisits,
  searchVisits,
  updateVisit,
  type Visit,
  type VisitTransition,
} from "../store/browserDatabase.ts";
import { summarizeVisits, SUMMARY_LIMIT, SUMMARY_SCAN, type HistoryRow } from "./historySummary.ts";

export type HistoryLog = {
  revision(): number;
  subscribe(onChange: (url: string | null) => void): () => void;
  record(url: string, title: string, transition: VisitTransition, profileSyncId: string | null, at: number): Visit | null;
  amend(visit: Visit, patch: { url?: string; title?: string }): Visit;
  summary(limit?: number, scan?: number): HistoryRow[];
  search(text: string, limit?: number): Visit[];
  pruneBefore(cutoff: number): void;
  clear(since: number | null): void;
  removeVisits(urls: readonly string[], profileSyncId: string | null): void;
  forget(matches: (url: string) => boolean): number;
};

export type HistoryLogLimits = {
  summaryLimit?: number;
  summaryScan?: number;
};

export function createHistoryLog(db: SqlDatabase, limits: HistoryLogLimits = {}): HistoryLog {
  const summaryLimit = limits.summaryLimit ?? SUMMARY_LIMIT;
  const summaryScan = limits.summaryScan ?? SUMMARY_SCAN;
  let nextId = maxVisitId(db);
  let visitCount = countVisits(db);
  let evictionFreeRecords = Math.max(0, Math.min(summaryLimit, summaryScan) - visitCount);
  let revision = 0;
  let cached: { revision: number; limit: number; scan: number; rows: HistoryRow[] } | null = null;
  const listeners = new Set<(url: string | null) => void>();
  const bump = (url: string | null) => {
    revision += 1;
    for (const listener of listeners) listener(url);
  };
  const resetAfterDelete = () => {
    visitCount = countVisits(db);
    evictionFreeRecords = Math.max(0, Math.min(summaryLimit, summaryScan) - visitCount);
    bump(null);
  };
  return {
    revision: () => revision,
    subscribe(onChange) {
      listeners.add(onChange);
      return () => {
        listeners.delete(onChange);
      };
    },
    record(url, title, transition, profileSyncId, at) {
      if (!isSyncableUrl(url)) return null;
      nextId += 1;
      visitCount += 1;
      const visit: Visit = { id: nextId, url, title, visitedAt: at, profileSyncId, transition };
      insertVisit(db, visit);
      const safe = evictionFreeRecords > 0;
      if (safe) evictionFreeRecords -= 1;
      bump(safe ? url : null);
      return visit;
    },
    amend(visit, patch) {
      const amended: Visit = {
        ...visit,
        url: patch.url && isSyncableUrl(patch.url) ? patch.url : visit.url,
        title: patch.title ? patch.title : visit.title,
      };
      updateVisit(db, amended);
      if (amended.url !== visit.url) {
        evictionFreeRecords = 0;
        bump(null);
      } else {
        bump(amended.url);
      }
      return amended;
    },
    summary(limit = summaryLimit, scan = summaryScan) {
      if (cached && cached.revision === revision && cached.limit === limit && cached.scan === scan) return cached.rows;
      const rows = summarizeVisits(newestVisits(db, scan), limit);
      cached = { revision, limit, scan, rows };
      if (limit === summaryLimit && scan === summaryScan) {
        evictionFreeRecords = Math.max(0, Math.min(summaryLimit - rows.length, summaryScan - visitCount));
      }
      return rows;
    },
    search(text, limit = 200) {
      const query = text.trim();
      return query ? searchVisits(db, query, limit) : newestVisits(db, limit);
    },
    pruneBefore(cutoff) {
      deleteVisitsBefore(db, cutoff);
      resetAfterDelete();
    },
    clear(since) {
      deleteVisitsSince(db, since);
      resetAfterDelete();
    },
    removeVisits(urls, profileSyncId) {
      if (!urls.length) return;
      deleteVisitsFor(db, urls, profileSyncId);
      resetAfterDelete();
    },
    forget(matches) {
      const urls = distinctVisitUrls(db).filter(matches);
      if (!urls.length) return 0;
      deleteVisitsEverywhere(db, urls);
      resetAfterDelete();
      return urls.length;
    },
  };
}
