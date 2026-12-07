import { ConflictError } from "./api.ts";
import type { Change, Envelope, VaultApi } from "./api.ts";
import { validId } from "./items.ts";
import type { Payload } from "./items.ts";
import { MAX_PAGE_ITEMS, SyncProtocolError, checkedPage, rebaseable, wellFormed } from "./pages.ts";
import { LockedError, StorageError, checkRollback } from "./vault.ts";
import type { LocalState, Pending, Txn, Vault } from "./vault.ts";

export const MAX_PUSH_ATTEMPTS = 3;
export const PULL_PAGE = 200;
export const MAX_PULL_PAGES = 100;
export const MAX_SYNC_PAGES = MAX_PULL_PAGES;
export const MAX_BATCH_CHANGES = 100;
export const MAX_BATCH_BYTES = 1_536 * 1024;

export type Resolution = { id: string; kept: "local" | "remote" | "copy" };

export type SyncReport = { pulled: number; pushed: number; resolutions: Resolution[]; rejected: number };

export type PageBudget = { remaining: number };

export function pageBudget(): PageBudget {
  return { remaining: MAX_SYNC_PAGES };
}

type Checked = { ok: true; payload: Payload | null } | { ok: false };

async function check(vault: Vault, envelope: unknown): Promise<Checked> {
  if (!wellFormed(envelope)) return { ok: false };
  try {
    return { ok: true, payload: await vault.open(envelope.id, envelope.kind, envelope.version, envelope.data, envelope.deleted) };
  } catch (error) {
    if (error instanceof LockedError) throw error;
    return { ok: false };
  }
}

function localPayload(vault: Vault, pending: Pending): Promise<Payload | null> {
  return pending.deleted ? Promise.resolve(null) : vault.openPending(pending);
}

async function fork(vault: Vault, txn: Txn, pending: Pending): Promise<Resolution> {
  const mine = await localPayload(vault, pending);
  const copy = mine ? await vault.seal(await vault.newId(), pending.kind, mine, 0, pending.updatedAt) : null;
  if (txn.state.pending[pending.id] === pending) delete txn.state.pending[pending.id];
  if (!copy) return { id: pending.id, kept: "remote" };
  txn.state.pending[copy.id] = copy;
  txn.after.push(() => vault.showPending(copy, mine));
  return { id: copy.id, kept: "copy" };
}

async function rebase(vault: Vault, txn: Txn, pending: Pending, remote: Envelope): Promise<Resolution> {
  if (!remote.deleted && remote.kind !== pending.kind) return fork(vault, txn, pending);
  if (!rebaseable(remote.version)) return pending.deleted ? { id: pending.id, kept: "local" } : fork(vault, txn, pending);
  return reseal(vault, txn, pending, remote.version);
}

async function reseal(vault: Vault, txn: Txn, pending: Pending, version: number): Promise<Resolution> {
  const mine = await localPayload(vault, pending);
  const next = await vault.seal(pending.id, pending.kind, mine, version, pending.updatedAt);
  txn.state.pending[pending.id] = next;
  txn.after.push(() => vault.showPending(next, mine));
  return { id: pending.id, kept: "local" };
}

export async function resolve(vault: Vault, txn: Txn, pending: Pending, remote: Envelope, theirs: Payload | null): Promise<Resolution> {
  const mine = await localPayload(vault, pending);
  if (!mine && !theirs) {
    delete txn.state.pending[pending.id];
    return { id: pending.id, kept: "remote" };
  }
  if (mine && !theirs) return rebase(vault, txn, pending, remote);
  if (theirs && pending.updatedAt > theirs.updatedAt) return rebase(vault, txn, pending, remote);
  delete txn.state.pending[pending.id];
  return { id: pending.id, kept: "remote" };
}

function flag(vault: Vault, txn: Txn, id: string): void {
  const pending = txn.state.pending[id];
  txn.after.push(() => {
    vault.rejected.add(id);
    vault.rejections++;
    if (!pending && !vault.items.has(id)) vault.damaged.add(id);
  });
}

async function reject(vault: Vault, txn: Txn, envelope: Partial<Envelope>, resolutions: Resolution[]): Promise<void> {
  const id = envelope.id;
  if (!validId(id)) return;
  const pending = txn.state.pending[id];
  if (pending && wellFormed(envelope) && rebaseable(envelope.version) && envelope.version > pending.baseVersion) resolutions.push(await reseal(vault, txn, pending, envelope.version));
  flag(vault, txn, id);
}

function behind(pending: Pending | undefined, envelope: Envelope): boolean {
  return !!pending && envelope.version > pending.baseVersion;
}

export async function apply(vault: Vault, txn: Txn, envelopes: unknown[], resolutions: Resolution[]): Promise<number> {
  let changed = 0;
  for (const raw of envelopes) {
    if (!raw || typeof raw !== "object") continue;
    const pending = wellFormed(raw) ? txn.state.pending[raw.id] : undefined;
    if (wellFormed(raw) && checkRollback(txn.state, raw) === "same" && !behind(pending, raw)) continue;
    const checked = await check(vault, raw);
    if (!checked.ok || !wellFormed(raw)) {
      await reject(vault, txn, raw, resolutions);
      continue;
    }
    const envelope = raw;
    if (pending) {
      if (pending.version === envelope.version && pending.data === envelope.data && pending.deleted === envelope.deleted) {
        delete txn.state.pending[envelope.id];
      } else if (pending.deleted && pending.baseVersion === 0) {
        resolutions.push(await rebase(vault, txn, pending, envelope));
      } else if (behind(pending, envelope)) {
        resolutions.push(await resolve(vault, txn, pending, envelope, checked.payload));
      }
    }
    txn.state.envelopes[envelope.id] = envelope;
    changed++;
    const settled = !txn.state.pending[envelope.id];
    txn.after.push(() => {
      vault.rejected.delete(envelope.id);
      if (settled) vault.show(envelope, checked.payload);
    });
  }
  return changed;
}

export async function pull(vault: Vault, api: VaultApi, resolutions: Resolution[] = [], budget: PageBudget = pageBudget()): Promise<number> {
  let pulled = 0;
  while (budget.remaining > 0) {
    budget.remaining--;
    const since = vault.state.cursor;
    const page = checkedPage(await api.pull(since, PULL_PAGE), since, PULL_PAGE);
    pulled += await vault.transact(async (txn) => {
      const changed = await apply(vault, txn, page.items, resolutions);
      txn.state.cursor = Math.max(txn.state.cursor, page.cursor);
      return changed;
    });
    if (!page.hasMore) return pulled;
  }
  throw new SyncProtocolError(`the server kept sending more than ${MAX_PULL_PAGES} pages of updates; sync stopped and will try again later`);
}

export function changesOf(state: LocalState, deletesOnly = false): Change[] {
  return Object.values(state.pending)
    .filter((pending) => !deletesOnly || pending.deleted)
    .map((pending) => ({
    id: pending.id,
    kind: pending.kind,
    expectedVersion: pending.baseVersion,
    data: pending.data,
    deleted: pending.deleted,
  }));
}

export function batches(changes: Change[], maxChanges = MAX_BATCH_CHANGES, maxBytes = MAX_BATCH_BYTES): Change[][] {
  const result: Change[][] = [];
  let batch: Change[] = [];
  let bytes = 0;
  for (const change of changes) {
    const size = JSON.stringify(change).length + 1;
    if (batch.length && (batch.length >= maxChanges || bytes + size > maxBytes)) {
      result.push(batch);
      batch = [];
      bytes = 0;
    }
    batch.push(change);
    bytes += size;
  }
  if (batch.length) result.push(batch);
  return result;
}

async function showTrusted(vault: Vault, txn: Txn, id: string): Promise<void> {
  const trusted = txn.state.envelopes[id];
  const checked = trusted ? await check(vault, trusted) : ({ ok: false } as const);
  txn.after.push(() => {
    if (trusted && checked.ok) vault.show(trusted, checked.payload);
    else vault.items.delete(id);
  });
}

async function settle(vault: Vault, txn: Txn, error: ConflictError, sent: Set<string>, resolutions: Resolution[]): Promise<void> {
  for (const id of error.missing) {
    const pending = sent.has(id) ? txn.state.pending[id] : undefined;
    if (!pending) continue;
    if (pending.deleted) delete txn.state.pending[id];
    else resolutions.push(await fork(vault, txn, pending));
    await showTrusted(vault, txn, id);
  }
  const conflicts: Envelope[] = [];
  for (const remote of error.conflicts) {
    if (!wellFormed(remote) || !sent.has(remote.id)) continue;
    if (!(await check(vault, remote)).ok) {
      flag(vault, txn, remote.id);
      continue;
    }
    const pending = txn.state.pending[remote.id];
    if (pending && !remote.deleted && remote.kind !== pending.kind) resolutions.push(await fork(vault, txn, pending));
    conflicts.push(remote);
  }
  await apply(vault, txn, conflicts, resolutions);
  for (const stale of error.stale) {
    const known = sent.has(stale.id) ? txn.state.envelopes[stale.id] : undefined;
    if (known && known.version === stale.version) await apply(vault, txn, [known], resolutions);
  }
}

function landed(state: LocalState, change: Change): boolean {
  const pending = state.pending[change.id];
  return !pending || pending.data !== change.data || pending.baseVersion !== change.expectedVersion;
}

export async function push(vault: Vault, api: VaultApi, resolutions: Resolution[] = [], budget: PageBudget = pageBudget(), deletesOnly = false): Promise<number> {
  if (!vault.unlocked) return 0;
  let pushed = 0;
  let failures = 0;
  const rounds = (batches(changesOf(vault.state, deletesOnly)).length + 1) * MAX_PUSH_ATTEMPTS;
  for (let round = 0; ; round++) {
    const [batch] = batches(changesOf(vault.state, deletesOnly));
    if (!batch) return pushed;
    const sent = new Set(batch.map((change) => change.id));
    const since = vault.state.cursor;
    try {
      const result = await api.sync(since, batch);
      const page = checkedPage(result, since, MAX_PAGE_ITEMS);
      const applied = Array.isArray(result.applied) ? result.applied.filter((envelope) => wellFormed(envelope) && sent.has(envelope.id)) : [];
      await vault.transact(async (txn) => {
        await apply(vault, txn, applied, resolutions);
        await apply(vault, txn, page.items, resolutions);
        txn.state.cursor = Math.max(txn.state.cursor, page.cursor);
      });
      if (page.hasMore) await pull(vault, api, resolutions, budget);
      const count = batch.filter((change) => landed(vault.state, change)).length;
      pushed += count;
      failures = count ? 0 : failures + 1;
    } catch (error) {
      if (!(error instanceof ConflictError)) throw error;
      failures++;
      await vault.transact((txn) => settle(vault, txn, error, sent, resolutions));
      if (error.truncated) await pull(vault, api, resolutions, budget);
    }
    if (failures >= MAX_PUSH_ATTEMPTS || round >= rounds) throw new Error("the vault kept changing on another device; try syncing again");
  }
}

export async function syncNow(vault: Vault, api: VaultApi): Promise<SyncReport> {
  const resolutions: Resolution[] = [];
  const before = vault.rejections;
  const budget = pageBudget();
  let pulled: number;
  try {
    pulled = await pull(vault, api, resolutions, budget);
  } catch (error) {
    if (error instanceof StorageError) await push(vault, api, resolutions, budget, true).catch(() => {});
    throw error;
  }
  const pushed = await push(vault, api, resolutions, budget);
  return { pulled, pushed, resolutions, rejected: vault.rejections - before };
}
