import type { Envelope, KeyRecord } from "./api.ts";
import type { CryptoBackend } from "./backend.ts";
import { toBase64Url, wipe } from "./bytes.ts";
import { VaultCryptoError, deriveAccountKeys, newVaultKey, openItem, sealItem, unwrapVaultKey, wrapVaultKey } from "./crypto.ts";
import type { AccountKeys } from "./crypto.ts";
import { isKind, normalizePayload, validId } from "./items.ts";
import type { Kind, Payload, VaultItem } from "./items.ts";

export const STATE_KEY = "vault";

export type Pending = { id: string; kind: Kind; baseVersion: number; version: number; data: string | null; updatedAt: number };

export type LocalState = {
  server: string;
  userId: string;
  cursor: number;
  key: KeyRecord | null;
  envelopes: Record<string, Envelope>;
  pending: Record<string, Pending>;
};

export type Storage = { get(key: string): Promise<unknown>; set(key: string, value: unknown): Promise<void> };

export class RollbackError extends Error {
  itemId: string;

  constructor(itemId: string) {
    super("the server sent an older copy of an item than this device has already seen");
    this.name = "RollbackError";
    this.itemId = itemId;
  }
}

export function emptyState(server: string, userId: string): LocalState {
  return { server, userId, cursor: 0, key: null, envelopes: {}, pending: {} };
}

function validState(value: unknown, server: string, userId: string): LocalState | null {
  if (!value || typeof value !== "object") return null;
  const state = value as LocalState;
  if (state.server !== server || state.userId !== userId || typeof state.cursor !== "number") return null;
  if (!state.envelopes || typeof state.envelopes !== "object" || !state.pending || typeof state.pending !== "object") return null;
  return state;
}

export class Vault {
  backend: CryptoBackend;
  storage: Storage;
  state: LocalState;
  vaultKey: Uint8Array | null = null;
  items = new Map<string, VaultItem>();
  damaged = new Set<string>();
  now: () => number;

  constructor(backend: CryptoBackend, storage: Storage, state: LocalState, now: () => number = Date.now) {
    this.backend = backend;
    this.storage = storage;
    this.state = state;
    this.now = now;
  }

  static async load(backend: CryptoBackend, storage: Storage, server: string, userId: string, now?: () => number): Promise<Vault> {
    const stored = validState(await storage.get(STATE_KEY), server, userId);
    return new Vault(backend, storage, stored ?? emptyState(server, userId), now);
  }

  get unlocked(): boolean {
    return this.vaultKey !== null;
  }

  async persist(): Promise<void> {
    await this.storage.set(STATE_KEY, this.state);
  }

  async create(keys: AccountKeys, kdf: KeyRecord["kdf"]): Promise<{ wrappedKey: string; keyVersion: number }> {
    const vaultKey = await newVaultKey(this.backend);
    const wrappedKey = await wrapVaultKey(this.backend, keys.wrapKey, vaultKey, this.state.userId, 1);
    this.state.key = { keyVersion: 1, wrappedKey, kdf };
    this.vaultKey = vaultKey;
    wipe(keys.authKey, keys.wrapKey);
    await this.persist();
    return { wrappedKey, keyVersion: 1 };
  }

  async adoptKey(record: KeyRecord, keys: AccountKeys, kdf: KeyRecord["kdf"]): Promise<void> {
    try {
      this.vaultKey = await unwrapVaultKey(this.backend, keys.wrapKey, record.wrappedKey, this.state.userId, record.keyVersion);
    } finally {
      wipe(keys.authKey, keys.wrapKey);
    }
    this.state.key = { keyVersion: record.keyVersion, wrappedKey: record.wrappedKey, kdf };
    await this.persist();
    await this.decryptAll();
  }

  async unlock(password: string): Promise<void> {
    const record = this.state.key;
    if (!record) throw new Error("this device has no vault key yet; sign in again");
    const keys = await deriveAccountKeys(this.backend, password, record.kdf);
    try {
      this.vaultKey = await unwrapVaultKey(this.backend, keys.wrapKey, record.wrappedKey, this.state.userId, record.keyVersion);
    } catch (error) {
      if (error instanceof VaultCryptoError && error.code === "tampered") throw new Error("the master password is wrong");
      throw error;
    } finally {
      wipe(keys.authKey, keys.wrapKey);
    }
    await this.decryptAll();
  }

  lock(): void {
    wipe(this.vaultKey);
    this.vaultKey = null;
    this.items.clear();
    this.damaged.clear();
  }

  private key(): Uint8Array {
    if (!this.vaultKey) throw new Error("the vault is locked");
    return this.vaultKey;
  }

  async open(id: string, kind: string, version: number, data: string): Promise<Payload> {
    if (!isKind(kind)) throw new VaultCryptoError("format", "the item has an unknown kind");
    const payload = await openItem(this.backend, this.key(), { userId: this.state.userId, itemId: id, version, kind }, data);
    return normalizePayload(kind, payload, this.now());
  }

  async decryptAll(): Promise<void> {
    this.items.clear();
    this.damaged.clear();
    for (const envelope of Object.values(this.state.envelopes)) await this.decryptEnvelope(envelope);
    for (const pending of Object.values(this.state.pending)) await this.decryptPending(pending);
  }

  async decryptEnvelope(envelope: Envelope): Promise<void> {
    if (!this.unlocked || this.state.pending[envelope.id]) return;
    if (envelope.deleted || !envelope.data) {
      this.items.delete(envelope.id);
      return;
    }
    try {
      const data = await this.open(envelope.id, envelope.kind, envelope.version, envelope.data);
      this.items.set(envelope.id, { id: envelope.id, kind: envelope.kind as Kind, version: envelope.version, revision: envelope.revision, data });
      this.damaged.delete(envelope.id);
    } catch {
      this.items.delete(envelope.id);
      this.damaged.add(envelope.id);
    }
  }

  async decryptPending(pending: Pending): Promise<void> {
    if (!this.unlocked) return;
    if (!pending.data) {
      this.items.delete(pending.id);
      return;
    }
    const data = await this.open(pending.id, pending.kind, pending.version, pending.data);
    this.items.set(pending.id, { id: pending.id, kind: pending.kind, version: pending.version, revision: 0, data });
  }

  async newId(): Promise<string> {
    return toBase64Url(await this.backend.random(18));
  }

  async stage(id: string, kind: Kind, payload: Payload | null, baseVersion: number, updatedAt: number): Promise<Pending> {
    const version = baseVersion + 1;
    const data = payload ? await sealItem(this.backend, this.key(), { userId: this.state.userId, itemId: id, version, kind }, payload) : null;
    const pending: Pending = { id, kind, baseVersion, version, data, updatedAt };
    this.state.pending[id] = pending;
    return pending;
  }

  async save(kind: Kind, raw: unknown, existingId?: string, edited = true): Promise<VaultItem> {
    const id = existingId ?? (await this.newId());
    if (!validId(id)) throw new Error("the item id isn't valid");
    const current = this.state.envelopes[id];
    if (current && !current.deleted && current.kind !== kind) throw new Error("an item can't change its kind");
    const stamped = edited ? { ...(raw as Record<string, unknown>), updatedAt: this.now() } : raw;
    const payload = normalizePayload(kind, stamped, this.now());
    const base = this.state.pending[id]?.baseVersion ?? current?.version ?? 0;
    const pending = await this.stage(id, kind, payload, base, payload.updatedAt);
    const item: VaultItem = { id, kind, version: pending.version, revision: 0, data: payload };
    this.items.set(id, item);
    await this.persist();
    return item;
  }

  async remove(id: string): Promise<void> {
    const current = this.state.envelopes[id];
    const pending = this.state.pending[id];
    const kind = (pending?.kind ?? current?.kind) as Kind | undefined;
    if (!kind) return;
    if (!current || current.deleted) delete this.state.pending[id];
    else await this.stage(id, kind, null, pending?.baseVersion ?? current.version, this.now());
    this.items.delete(id);
    await this.persist();
  }

  checkRollback(envelope: Envelope): "new" | "same" {
    const known = this.state.envelopes[envelope.id];
    if (!known || envelope.version > known.version) return "new";
    if (envelope.version === known.version && envelope.data === known.data && envelope.deleted === known.deleted) return "same";
    throw new RollbackError(envelope.id);
  }

  list(): VaultItem[] {
    return [...this.items.values()];
  }
}
