import { MAX_RESPONSE_BYTES, checkChanges, withinBudget } from "./repository.ts";
import type { Applied, AuditEvent, Change, Envelope, KeyRecord, KeyWrite, Page, VaultRepository } from "./repository.ts";

type UserRow = { id: string; email: string; kdf?: string };

export class MemoryRepository implements VaultRepository {
  users: () => UserRow[];
  keys = new Map<string, KeyRecord>();
  items = new Map<string, Map<string, Envelope>>();
  cursors = new Map<string, number>();
  events: { userId: string; event: AuditEvent; itemCount: number }[] = [];
  queue: Promise<unknown> = Promise.resolve();
  now: () => number;

  constructor(users: () => UserRow[] = () => [], now: () => number = Date.now) {
    this.users = users;
    this.now = now;
  }

  private serial<T>(work: () => T): Promise<T> {
    const next = this.queue.then(work);
    this.queue = next.catch(() => {});
    return next;
  }

  async ping(): Promise<boolean> {
    return true;
  }

  async kdfForEmail(email: string): Promise<string | null> {
    return this.users().find((user) => user.email === email)?.kdf ?? null;
  }

  async getKey(userId: string): Promise<KeyRecord | null> {
    const found = this.keys.get(userId);
    return found ? { ...found } : null;
  }

  putKey(userId: string, expectedKeyVersion: number, wrappedKey: string): Promise<KeyWrite> {
    return this.serial(() => {
      const current = this.keys.get(userId) ?? null;
      if ((current?.keyVersion ?? 0) !== expectedKeyVersion) return { ok: false as const, current: current ? { ...current } : null };
      const keyVersion = expectedKeyVersion + 1;
      this.keys.set(userId, { keyVersion, wrappedKey });
      this.events.push({ userId, event: current ? "key.rotated" : "key.created", itemCount: 0 });
      return { ok: true as const, keyVersion };
    });
  }

  async listItems(userId: string, since: number, limit: number, budget = MAX_RESPONSE_BYTES): Promise<Page> {
    const all = [...(this.items.get(userId)?.values() ?? [])].filter((item) => item.revision > since).sort((a, b) => a.revision - b.revision);
    const items = withinBudget(all, limit, budget).map((item) => ({ ...item }));
    return { items, nextRevision: items.length ? items[items.length - 1].revision : since, hasMore: all.length > items.length };
  }

  applyChanges(userId: string, changes: Change[]): Promise<Applied> {
    checkChanges(changes);
    return this.serial(() => {
      const items = this.items.get(userId) ?? new Map<string, Envelope>();
      const conflicts: Envelope[] = [];
      const missing: string[] = [];
      for (const change of changes) {
        const current = items.get(change.id);
        if (!current && change.data === null) missing.push(change.id);
        else if ((current?.version ?? 0) !== change.expectedVersion) {
          if (current) conflicts.push({ ...current });
          else missing.push(change.id);
        } else if (current && change.data !== null && !current.deleted && current.kind !== change.kind) {
          conflicts.push({ ...current });
        }
      }
      if (conflicts.length || missing.length) return { ok: false as const, conflicts, missing };
      let revision = this.cursors.get(userId) ?? 0;
      const applied = changes.map((change) => {
        revision += 1;
        const envelope: Envelope = {
          id: change.id,
          kind: change.data === null ? (items.get(change.id)?.kind ?? change.kind) : change.kind,
          version: change.expectedVersion + 1,
          revision,
          deleted: change.data === null,
          data: change.data,
          updatedAt: new Date(this.now()).toISOString(),
        };
        items.set(change.id, envelope);
        return { ...envelope };
      });
      this.items.set(userId, items);
      this.cursors.set(userId, revision);
      this.events.push({ userId, event: "items.synced", itemCount: applied.length });
      return { ok: true as const, applied };
    });
  }

  async audit(userId: string, event: AuditEvent, itemCount: number): Promise<void> {
    this.events.push({ userId, event, itemCount });
  }
}
