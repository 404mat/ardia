import { transaction } from "./db.ts";
import type { Row, SqlClient, SqlPool } from "./db.ts";
import { InvalidChange, checkChanges, iso } from "./repository.ts";
import type { Applied, AuditEvent, Change, Envelope, KeyRecord, KeyWrite, Kind, Page, VaultRepository } from "./repository.ts";

const ITEM_COLUMNS = "item_id, kind, version, revision, deleted, data, updated_at";

function envelopeOf(row: Row): Envelope {
  return {
    id: String(row.item_id),
    kind: row.kind as Kind,
    version: Number(row.version),
    revision: Number(row.revision),
    deleted: Boolean(row.deleted),
    data: row.data === null || row.data === undefined ? null : String(row.data),
    updatedAt: iso(row.updated_at),
  };
}

function keyOf(row: Row | undefined): KeyRecord | null {
  return row ? { keyVersion: Number(row.key_version), wrappedKey: String(row.wrapped_key) } : null;
}

async function audit(client: SqlClient | SqlPool, userId: string, event: AuditEvent, itemCount: number): Promise<void> {
  await client.query("INSERT INTO vault_audit_events (user_id, event, item_count) VALUES ($1, $2, $3)", [userId, event, itemCount]);
}

export class PostgresRepository implements VaultRepository {
  pool: SqlPool;

  constructor(pool: SqlPool) {
    this.pool = pool;
  }

  async ping(): Promise<boolean> {
    try {
      const result = await this.pool.query<{ ok: number }>("SELECT 1 AS ok");
      return Number(result.rows[0]?.ok) === 1;
    } catch {
      return false;
    }
  }

  async kdfForEmail(email: string): Promise<string | null> {
    const result = await this.pool.query<{ kdf: string }>('SELECT "kdf" FROM "user" WHERE "email" = $1', [email]);
    return result.rows[0]?.kdf ?? null;
  }

  async getKey(userId: string): Promise<KeyRecord | null> {
    const result = await this.pool.query("SELECT key_version, wrapped_key FROM vault_keys WHERE user_id = $1", [userId]);
    return keyOf(result.rows[0]);
  }

  async putKey(userId: string, expectedKeyVersion: number, wrappedKey: string): Promise<KeyWrite> {
    return transaction(this.pool, async (client) => {
      const found = await client.query("SELECT key_version, wrapped_key FROM vault_keys WHERE user_id = $1 FOR UPDATE", [userId]);
      const current = keyOf(found.rows[0]);
      if ((current?.keyVersion ?? 0) !== expectedKeyVersion) return { ok: false, current };
      if (!current) {
        const inserted = await client.query(
          "INSERT INTO vault_keys (user_id, key_version, wrapped_key) VALUES ($1, 1, $2) ON CONFLICT (user_id) DO NOTHING RETURNING key_version",
          [userId, wrappedKey],
        );
        if (inserted.rows.length === 0) return { ok: false, current: await this.getKey(userId) };
        await audit(client, userId, "key.created", 0);
        return { ok: true, keyVersion: 1 };
      }
      const next = expectedKeyVersion + 1;
      await client.query("UPDATE vault_keys SET key_version = $2, wrapped_key = $3, updated_at = now() WHERE user_id = $1", [userId, next, wrappedKey]);
      await audit(client, userId, "key.rotated", 0);
      return { ok: true, keyVersion: next };
    });
  }

  async listItems(userId: string, since: number, limit: number): Promise<Page> {
    const result = await this.pool.query(
      `SELECT ${ITEM_COLUMNS} FROM vault_items WHERE user_id = $1 AND revision > $2 ORDER BY revision ASC LIMIT $3`,
      [userId, since, limit + 1],
    );
    const items = result.rows.slice(0, limit).map(envelopeOf);
    return { items, nextRevision: items.length ? items[items.length - 1].revision : since, hasMore: result.rows.length > limit };
  }

  async applyChanges(userId: string, changes: Change[]): Promise<Applied> {
    checkChanges(changes);
    return transaction(this.pool, async (client) => {
      await client.query("INSERT INTO vault_cursors (user_id) VALUES ($1) ON CONFLICT (user_id) DO NOTHING", [userId]);
      const cursor = await client.query("SELECT revision FROM vault_cursors WHERE user_id = $1 FOR UPDATE", [userId]);
      let revision = Number(cursor.rows[0]?.revision ?? 0);
      const found = await client.query(
        `SELECT ${ITEM_COLUMNS} FROM vault_items WHERE user_id = $1 AND item_id = ANY($2::text[]) FOR UPDATE`,
        [userId, changes.map((change) => change.id)],
      );
      const existing = new Map(found.rows.map((row) => [String(row.item_id), envelopeOf(row)]));
      const conflicts: Envelope[] = [];
      const missing: string[] = [];
      for (const change of changes) {
        const current = existing.get(change.id);
        if (!current && change.data === null) missing.push(change.id);
        else if ((current?.version ?? 0) !== change.expectedVersion) {
          if (current) conflicts.push(current);
          else missing.push(change.id);
        } else if (current && change.data !== null && !current.deleted && current.kind !== change.kind) {
          throw new InvalidChange("an item can't change its kind");
        }
      }
      if (conflicts.length || missing.length) return { ok: false, conflicts, missing };
      const applied: Envelope[] = [];
      for (const change of changes) {
        revision += 1;
        const written = await client.query(
          `INSERT INTO vault_items (user_id, item_id, kind, version, revision, deleted, data, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, now())
           ON CONFLICT (user_id, item_id) DO UPDATE SET kind = EXCLUDED.kind, version = EXCLUDED.version,
             revision = EXCLUDED.revision, deleted = EXCLUDED.deleted, data = EXCLUDED.data, updated_at = now()
           RETURNING ${ITEM_COLUMNS}`,
          [userId, change.id, change.data === null ? (existing.get(change.id)?.kind ?? change.kind) : change.kind, change.expectedVersion + 1, revision, change.data === null, change.data],
        );
        applied.push(envelopeOf(written.rows[0]));
      }
      await client.query("UPDATE vault_cursors SET revision = $2 WHERE user_id = $1", [userId, revision]);
      await audit(client, userId, "items.synced", applied.length);
      return { ok: true, applied };
    });
  }

  async audit(userId: string, event: AuditEvent, itemCount: number): Promise<void> {
    await audit(this.pool, userId, event, itemCount);
  }
}
