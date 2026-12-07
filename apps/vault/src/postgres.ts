import { transaction } from "./db.ts";
import type { Row, SqlClient, SqlPool } from "./db.ts";
import { ENVELOPE_OVERHEAD_BYTES, MAX_RESPONSE_BYTES, checkChanges, iso } from "./repository.ts";
import type { Applied, AuditEvent, Change, Envelope, KeyRecord, KeyWrite, Kind, Page, VaultRepository } from "./repository.ts";

const ITEM_COLUMNS = "item_id, kind, version, revision, deleted, data, updated_at";

const BUDGETED_PAGE = `WITH ranked AS (
  SELECT revision, row_number() OVER ordered AS position, sum(coalesce(octet_length(data), 0) + $4) OVER ordered AS running
  FROM vault_items WHERE user_id = $1 AND revision > $2
  WINDOW ordered AS (ORDER BY revision ROWS UNBOUNDED PRECEDING)
  ORDER BY revision ASC LIMIT $3
)
SELECT items.item_id, items.kind, items.version, items.revision, items.deleted, items.data, items.updated_at
FROM ranked LEFT JOIN vault_items items
  ON items.user_id = $1 AND items.revision = ranked.revision AND ranked.position <= $5 AND (ranked.position = 1 OR ranked.running <= $6)
ORDER BY ranked.revision ASC`;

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

  async listItems(userId: string, since: number, limit: number, budget = MAX_RESPONSE_BYTES): Promise<Page> {
    const result = await this.pool.query(BUDGETED_PAGE, [userId, since, limit + 1, ENVELOPE_OVERHEAD_BYTES, limit, budget]);
    const items = result.rows.filter((row) => row.item_id !== null && row.item_id !== undefined).map(envelopeOf);
    return { items, nextRevision: items.length ? items[items.length - 1].revision : since, hasMore: result.rows.length > items.length };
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
          conflicts.push(current);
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
