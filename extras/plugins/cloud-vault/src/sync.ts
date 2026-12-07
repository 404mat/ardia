import { ConflictError } from "./api.ts";
import type { Change, Envelope, VaultApi } from "./api.ts";
import type { Kind, Payload } from "./items.ts";
import type { Pending, Vault } from "./vault.ts";

export const MAX_PUSH_ATTEMPTS = 3;
export const PULL_PAGE = 200;

export type Resolution = { id: string; kept: "local" | "remote" };

export type SyncReport = { pulled: number; pushed: number; resolutions: Resolution[] };

function remoteTime(envelope: Envelope, payload: Payload | null): number {
  if (payload) return payload.updatedAt;
  const parsed = Date.parse(envelope.updatedAt);
  return Number.isFinite(parsed) ? parsed : 0;
}

async function localPayload(vault: Vault, pending: Pending): Promise<Payload | null> {
  return pending.data ? vault.open(pending.id, pending.kind, pending.version, pending.data) : null;
}

export async function resolve(vault: Vault, pending: Pending, remote: Envelope): Promise<Resolution> {
  const mine = await localPayload(vault, pending);
  let theirs: Payload | null = null;
  if (!remote.deleted && remote.data) {
    try {
      theirs = await vault.open(remote.id, remote.kind, remote.version, remote.data);
    } catch {
      theirs = null;
    }
  }
  const remoteGone = remote.deleted || !theirs;
  if (!mine && remoteGone) {
    delete vault.state.pending[pending.id];
    return { id: pending.id, kept: "remote" };
  }
  if (pending.updatedAt > remoteTime(remote, theirs)) {
    if (!mine) await vault.stage(pending.id, remote.kind as Kind, null, remote.version, pending.updatedAt);
    else await vault.stage(pending.id, pending.kind, mine, remote.version, pending.updatedAt);
    return { id: pending.id, kept: "local" };
  }
  delete vault.state.pending[pending.id];
  return { id: pending.id, kept: "remote" };
}

export async function apply(vault: Vault, envelopes: Envelope[], resolutions: Resolution[]): Promise<number> {
  let changed = 0;
  for (const envelope of envelopes) {
    if (vault.checkRollback(envelope) === "same") continue;
    const pending = vault.state.pending[envelope.id];
    vault.state.envelopes[envelope.id] = envelope;
    changed++;
    if (pending) {
      if (pending.version === envelope.version && pending.data === envelope.data) {
        delete vault.state.pending[envelope.id];
      } else if (envelope.version > pending.baseVersion && vault.unlocked) {
        resolutions.push(await resolve(vault, pending, envelope));
      }
    }
    const still = vault.state.pending[envelope.id];
    if (still) await vault.decryptPending(still);
    else await vault.decryptEnvelope(envelope);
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

export async function push(vault: Vault, api: VaultApi, resolutions: Resolution[] = []): Promise<number> {
  if (!vault.unlocked) return 0;
  for (let attempt = 0; attempt < MAX_PUSH_ATTEMPTS; attempt++) {
    const changes = changesOf(vault);
    if (changes.length === 0) return 0;
    try {
      const result = await api.sync(vault.state.cursor, changes);
      await apply(vault, [...result.applied, ...result.items], resolutions);
      if (result.nextRevision > vault.state.cursor && !result.hasMore) vault.state.cursor = result.nextRevision;
      await vault.persist();
      if (result.hasMore) await pull(vault, api, resolutions);
      return changes.length;
    } catch (error) {
      if (!(error instanceof ConflictError)) throw error;
      await apply(vault, error.conflicts, resolutions);
      await vault.persist();
    }
  }
  throw new Error("the vault kept changing on another device; try syncing again");
}

export async function syncNow(vault: Vault, api: VaultApi): Promise<SyncReport> {
  const resolutions: Resolution[] = [];
  const pulled = await pull(vault, api, resolutions);
  const pushed = await push(vault, api, resolutions);
  return { pulled, pushed, resolutions };
}
