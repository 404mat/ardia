export const KINDS = ["login", "card", "address", "note", "passkey"] as const;
export type Kind = (typeof KINDS)[number];

export const ITEM_ID = /^[A-Za-z0-9_-]{16,64}$/;
export const ENVELOPE = /^[A-Za-z0-9_-]+$/;
export const ENVELOPE_VERSION = 1;
export const MIN_ENVELOPE_BYTES = 1 + 12 + 16;
export const MAX_ENVELOPE_CHARS = 96 * 1024;
export const MIN_WRAPPED_KEY_CHARS = 40;
export const MAX_WRAPPED_KEY_CHARS = 512;
export const MAX_BATCH = 100;
export const MAX_PAGE = 500;
export const DEFAULT_PAGE = 200;
export const MAX_RESPONSE_BYTES = 2 * 1024 * 1024;
export const ENVELOPE_OVERHEAD_BYTES = 256;

export type Envelope = {
  id: string;
  kind: Kind;
  version: number;
  revision: number;
  deleted: boolean;
  data: string | null;
  updatedAt: string;
};

export type Change = { id: string; kind: Kind; expectedVersion: number; data: string | null };

export type KeyRecord = { keyVersion: number; wrappedKey: string };

export type Page = { items: Envelope[]; nextRevision: number; hasMore: boolean };

export type Applied = { ok: true; applied: Envelope[] } | { ok: false; conflicts: Envelope[]; missing: string[] };

export type KeyWrite = { ok: true; keyVersion: number } | { ok: false; current: KeyRecord | null };

export type AuditEvent = "key.created" | "key.rotated" | "items.synced" | "device.revoked";

export interface VaultRepository {
  ping(): Promise<boolean>;
  kdfForEmail(email: string): Promise<string | null>;
  getKey(userId: string): Promise<KeyRecord | null>;
  putKey(userId: string, expectedKeyVersion: number, wrappedKey: string): Promise<KeyWrite>;
  listItems(userId: string, since: number, limit: number, budget?: number): Promise<Page>;
  applyChanges(userId: string, changes: Change[]): Promise<Applied>;
  audit(userId: string, event: AuditEvent, itemCount: number): Promise<void>;
}

export class InvalidChange extends Error {
  constructor(message: string) {
    super(message);
    this.name = "InvalidChange";
  }
}

export function isKind(value: unknown): value is Kind {
  return typeof value === "string" && (KINDS as readonly string[]).includes(value);
}

function decodedLength(base64url: string): number {
  return Math.floor((base64url.length * 6) / 8);
}

export function envelopeProblem(data: string): string | null {
  if (data.length > MAX_ENVELOPE_CHARS) return "the envelope is too large";
  if (!ENVELOPE.test(data) || data.length % 4 === 1) return "the envelope must be base64url ciphertext";
  if (decodedLength(data) < MIN_ENVELOPE_BYTES) return "the envelope is too short to be ciphertext";
  const first = Buffer.from(data.slice(0, 4), "base64url")[0];
  if (first !== ENVELOPE_VERSION) return "the envelope has an unknown version";
  return null;
}

export function wrappedKeyProblem(wrappedKey: string): string | null {
  if (wrappedKey.length < MIN_WRAPPED_KEY_CHARS || wrappedKey.length > MAX_WRAPPED_KEY_CHARS) return "the wrapped key has the wrong size";
  return envelopeProblem(wrappedKey);
}

export function checkChanges(changes: Change[]): void {
  if (changes.length === 0 || changes.length > MAX_BATCH) throw new InvalidChange(`send 1 to ${MAX_BATCH} changes at a time`);
  const seen = new Set<string>();
  for (const change of changes) {
    if (!ITEM_ID.test(change.id)) throw new InvalidChange("an item id isn't valid");
    if (seen.has(change.id)) throw new InvalidChange("an item appears twice in one sync");
    seen.add(change.id);
    if (!isKind(change.kind)) throw new InvalidChange("an item kind isn't valid");
    if (!Number.isInteger(change.expectedVersion) || change.expectedVersion < 0) throw new InvalidChange("expectedVersion must be a whole number");
    if (change.data !== null) {
      const problem = envelopeProblem(change.data);
      if (problem) throw new InvalidChange(problem);
    }
  }
}

export function envelopeBytes(envelope: Pick<Envelope, "data">): number {
  return (envelope.data?.length ?? 0) + ENVELOPE_OVERHEAD_BYTES;
}

export function withinBudget<T extends Pick<Envelope, "data">>(candidates: T[], limit: number, budget: number): T[] {
  const kept: T[] = [];
  let used = 0;
  for (const candidate of candidates.slice(0, limit)) {
    used += envelopeBytes(candidate);
    if (kept.length && used > budget) break;
    kept.push(candidate);
  }
  return kept;
}

export function iso(value: unknown): string {
  if (value instanceof Date) return value.toISOString();
  const parsed = new Date(String(value));
  return Number.isNaN(parsed.getTime()) ? new Date(0).toISOString() : parsed.toISOString();
}
