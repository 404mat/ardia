import { ConflictError } from "./api.ts";
import type { Change, Envelope, VaultApi } from "./api.ts";
import { validId } from "./items.ts";
import type { Payload } from "./items.ts";
import { LockedError } from "./vault.ts";
import type { Pending, Vault } from "./vault.ts";

export const MAX_PUSH_ATTEMPTS = 3;
export const PULL_PAGE = 200;
export const MAX_BATCH_CHANGES = 100;
export const MAX_BATCH_BYTES = 1_536 * 1024;

export type Resolution = { id: string; kept: "local" | "remote" | "copy" };

export type SyncReport = { pulled: number; pushed: number; resolutions: Resolution[]; rejected: number };

type Checked = { ok: true; payload: Payload | null } | { ok: false };

async function check(vault: Vault, envelope: Envelope): Promise<Checked> {
  if (!validId(envelope.id) || !Number.isInteger(envelope.version) || envelope.version < 1) return { ok: false };
  if (envelope.deleted) return { ok: true, payload: null };
  if (!envelope.data) return { ok: false };
  try {
    return { ok: true, payload: await vault.open(envelope.id, envelope.kind, envelope.version, envelope.data) };
  } catch (error) {
    if (error instanceof LockedError) throw error;
    return { ok: false };
  }
}

async function localPayload(vault: Vault, pending: Pending): Promise<Payload | null> {
  return pending.data ? vault.open(pending.id, pending.kind, pending.version, pending.data) : null;
}

async function fork(vault: Vault, pending: Pending): Promise<Resolution> {
  const mine = await localPayload(vault, pending);
  delete vault.state.pending[pending.id];
  vault.items.delete(pending.id);
  if (!mine) return { id: pending.id, kept: "remote" };
  const id = await vault.newId();
  await vault.stage(id, pending.kind, mine, 0, pending.updatedAt);
  await vault.decryptPending(vault.state.pending[id]);
  return { id, kept: "copy" };
}

async function rebase(vault: Vault, pending: Pending, remote: Envelope): Promise<Resolution> {
  if (!remote.deleted && remote.kind !== pending.kind) return fork(vault, pending);
  const mine = await localPayload(vault, pending);
  await vault.stage(pending.id, pending.kind, mine, remote.version, pending.updatedAt);
  return { id: pending.id, kept: "local" };
}

export async function resolve(vault: Vault, pending: Pending, remote: Envelope, theirs: Payload | null): Promise<Resolution> {
  const mine = await localPayload(vault, pending);
  if (!mine && !theirs) {
    delete vault.state.pending[pending.id];
    return { id: pending.id, kept: "remote" };
  }
  if (mine && !theirs) return rebase(vault, pending, remote);
  if (theirs && pending.updatedAt > theirs.updatedAt) return rebase(vault, pending, remote);
  delete vault.state.pending[pending.id];
  return { id: pending.id, kept: "remote" };
}

async function reject(vault: Vault, envelope: Envelope, resolutions: Resolution[]): Promise<void> {
  if (!validId(envelope.id)) return;
  const pending = vault.state.pending[envelope.id];
  vault.rejected.add(envelope.id);
  vault.rejections++;
  if (pending && Number.isInteger(envelope.version) && envelope.version > pending.baseVersion) {
    resolutions.push(await rebase(vault, pending, envelope));
  }
  if (!pending && !vault.items.has(envelope.id)) vault.damaged.add(envelope.id);
}

export async function apply(vault: Vault, envelopes: Envelope[], resolutions: Resolution[]): Promise<number> {
  let changed = 0;
  for (const envelope of envelopes) {
    if (!envelope || typeof envelope !== "object") continue;
    if (validId(envelope.id) && vault.checkRollback(envelope) === "same") continue;
    const checked = await check(vault, envelope);
    if (!checked.ok) {
      await reject(vault, envelope, resolutions);
      continue;
    }
    const pending = vault.state.pending[envelope.id];
    vault.state.envelopes[envelope.id] = envelope;
    vault.rejected.delete(envelope.id);
    changed++;
    if (pending) {
      if (pending.version === envelope.version && pending.data === envelope.data && pending.kind === envelope.kind) {
        delete vault.state.pending[envelope.id];
      } else if (envelope.version > pending.baseVersion) {
        resolutions.push(await resolve(vault, pending, envelope, checked.payload));
      }
    }
    const still = vault.state.pending[envelope.id];
    if (still) await vault.decryptPending(still);
    else vault.show(envelope, checked.payload);
  }
  return changed;
}

export async function pull(vault: Vault, api: VaultApi, resolutions: Resolution[] = []): Promise<number> {
  let pulled = 0;
  for (;;) {
    const page = await api.pull(vault.state.cursor, PULL_PAGE);
    pulled += await apply(vault, page.items, resolutions);
    if (page.nextRevision > vault.state.cursor) vault.state.cursor = page.nextRevision;
    await vault.persist();
    if (!page.hasMore || page.items.length === 0) return pulled;
  }
}

function changesOf(vault: Vault): Change[] {
  return Object.values(vault.state.pending).map((pending) => ({
    id: pending.id,
    kind: pending.kind,
    expectedVersion: pending.baseVersion,
    data: pending.data,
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

async function settle(vault: Vault, error: ConflictError, resolutions: Resolution[]): Promise<void> {
  for (const id of error.missing) {
    const pending = vault.state.pending[id];
    if (!pending) continue;
    delete vault.state.envelopes[id];
    if (!pending.data) {
      delete vault.state.pending[id];
      vault.items.delete(id);
      resolutions.push({ id, kept: "remote" });
      continue;
    }
    await vault.stage(id, pending.kind, await localPayload(vault, pending), 0, pending.updatedAt);
    resolutions.push({ id, kept: "local" });
  }
  for (const remote of error.conflicts) {
    const pending = remote && typeof remote === "object" && validId(remote.id) ? vault.state.pending[remote.id] : undefined;
    if (pending && !remote.deleted && remote.kind !== pending.kind) resolutions.push(await fork(vault, pending));
  }
  await apply(vault, error.conflicts, resolutions);
}

function landed(vault: Vault, change: Change): boolean {
  const pending = vault.state.pending[change.id];
  return !pending || pending.data !== change.data || pending.baseVersion !== change.expectedVersion;
}

export async function push(vault: Vault, api: VaultApi, resolutions: Resolution[] = []): Promise<number> {
  if (!vault.unlocked) return 0;
  let pushed = 0;
  let failures = 0;
  const rounds = (batches(changesOf(vault)).length + 1) * MAX_PUSH_ATTEMPTS;
  for (let round = 0; ; round++) {
    const [batch] = batches(changesOf(vault));
    if (!batch) return pushed;
    try {
      const result = await api.sync(vault.state.cursor, batch);
      await apply(vault, [...result.applied, ...result.items], resolutions);
      if (result.nextRevision > vault.state.cursor && !result.hasMore) vault.state.cursor = result.nextRevision;
      await vault.persist();
      if (result.hasMore) await pull(vault, api, resolutions);
      const count = batch.filter((change) => landed(vault, change)).length;
      pushed += count;
      failures = count ? 0 : failures + 1;
    } catch (error) {
      if (!(error instanceof ConflictError)) throw error;
      failures++;
      await settle(vault, error, resolutions);
      await vault.persist();
    }
    if (failures >= MAX_PUSH_ATTEMPTS || round >= rounds) throw new Error("the vault kept changing on another device; try syncing again");
  }
}

export async function syncNow(vault: Vault, api: VaultApi): Promise<SyncReport> {
  const resolutions: Resolution[] = [];
  const before = vault.rejections;
  const pulled = await pull(vault, api, resolutions);
  const pushed = await push(vault, api, resolutions);
  return { pulled, pushed, resolutions, rejected: vault.rejections - before };
}
