import type { Envelope } from "./api.ts";
import { isKind, validId } from "./items.ts";

export const MAX_PAGE_ITEMS = 500;
export const MAX_VERSION = 2_147_483_647;

export class SyncProtocolError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "SyncProtocolError";
  }
}

export type CheckedPage = { items: Envelope[]; cursor: number; hasMore: boolean };

export function validVersion(version: unknown): version is number {
  return Number.isSafeInteger(version) && (version as number) >= 1 && (version as number) <= MAX_VERSION;
}

export function rebaseable(version: number): boolean {
  return validVersion(version) && version < MAX_VERSION;
}

export function wellFormed(value: unknown): value is Envelope {
  if (!value || typeof value !== "object") return false;
  const envelope = value as Record<string, unknown>;
  if (!validId(envelope.id) || !isKind(envelope.kind) || typeof envelope.deleted !== "boolean" || typeof envelope.data !== "string") return false;
  return validVersion(envelope.version) && Number.isSafeInteger(envelope.revision) && (envelope.revision as number) >= 1;
}

function revisionOf(value: unknown): number | null {
  if (!value || typeof value !== "object") return null;
  const revision = (value as Record<string, unknown>).revision;
  return Number.isSafeInteger(revision) && (revision as number) >= 1 ? (revision as number) : null;
}

export function checkedPage(raw: unknown, since: number, maxItems = MAX_PAGE_ITEMS): CheckedPage {
  if (!Number.isSafeInteger(since) || since < 0) throw new SyncProtocolError("this device's sync cursor isn't valid");
  if (!raw || typeof raw !== "object") throw new SyncProtocolError("the server sent a sync page Cloud Vault can't read");
  const page = raw as Record<string, unknown>;
  if (!Array.isArray(page.items) || typeof page.hasMore !== "boolean" || page.items.length > maxItems) {
    throw new SyncProtocolError("the server sent a sync page Cloud Vault can't read");
  }
  let cursor = since;
  for (const item of page.items) {
    const revision = revisionOf(item);
    if (revision === null || revision <= cursor) throw new SyncProtocolError("the server sent updates out of order; sync stopped so nothing is skipped");
    cursor = revision;
  }
  if (page.nextRevision !== cursor) throw new SyncProtocolError("the server's sync cursor skipped past the updates it sent; sync stopped so nothing is skipped");
  if (page.hasMore && cursor <= since) throw new SyncProtocolError("the server said more updates were waiting but sent none; sync stopped");
  return { items: page.items as Envelope[], cursor, hasMore: page.hasMore };
}
