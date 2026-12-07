import { ApiError, VaultApi } from "./api.ts";
import type { SessionInfo } from "./api.ts";
import type { CryptoBackend } from "./backend.ts";
import { authSecret, deriveAccountKeys, newKdf, validKdf } from "./crypto.ts";
import type { AccountKeys, KdfParams } from "./crypto.ts";
import { wipe } from "./bytes.ts";

export const SESSION_SECRET = "session";
export const MIN_MASTER_PASSWORD = 12;

export type SecretStore = {
  get(key: string): Promise<string | null>;
  set(key: string, value: string): Promise<void>;
  remove(key: string): Promise<void>;
};

export type StoredSession = { server: string; token: string; userId: string; email: string };

export type Signed = { session: StoredSession; keys: AccountKeys; kdf: KdfParams };

export function normalizeEmail(email: string): string {
  const trimmed = email.trim().toLowerCase();
  if (!/^[^\s@]{1,64}@[^\s@]{1,253}\.[^\s@]{2,}$/.test(trimmed)) throw new Error("enter a valid email address");
  return trimmed;
}

function parseStored(raw: string | null): StoredSession | null {
  if (!raw) return null;
  try {
    const value = JSON.parse(raw) as Partial<StoredSession>;
    if (typeof value.server === "string" && typeof value.token === "string" && typeof value.userId === "string") {
      return { server: value.server, token: value.token, userId: value.userId, email: value.email ?? "" };
    }
  } catch {}
  return null;
}

export class AuthClient {
  api: VaultApi;
  backend: CryptoBackend;
  secrets: SecretStore;

  constructor(api: VaultApi, backend: CryptoBackend, secrets: SecretStore) {
    this.api = api;
    this.backend = backend;
    this.secrets = secrets;
  }

  private async remember(token: string, userId: string, email: string): Promise<StoredSession> {
    const session = { server: this.api.server, token, userId, email };
    await this.secrets.set(SESSION_SECRET, JSON.stringify(session));
    return session;
  }

  async signUp(rawEmail: string, password: string): Promise<Signed> {
    const email = normalizeEmail(rawEmail);
    if (password.length < MIN_MASTER_PASSWORD) throw new Error(`use a master password of at least ${MIN_MASTER_PASSWORD} characters`);
    const kdf = await newKdf(this.backend);
    const keys = await deriveAccountKeys(this.backend, password, kdf);
    try {
      const signed = await this.api.signUp(email, authSecret(keys.authKey), kdf);
      return { session: await this.remember(signed.token, signed.userId, signed.email || email), keys, kdf };
    } catch (error) {
      wipe(keys.authKey, keys.wrapKey);
      throw error;
    }
  }

  async signIn(rawEmail: string, password: string, expectedUserId?: string): Promise<Signed> {
    const email = normalizeEmail(rawEmail);
    const kdf = validKdf(await this.api.prelogin(email));
    if (!kdf) throw new Error("the server sent key settings Cloud Vault won't use");
    const keys = await deriveAccountKeys(this.backend, password, kdf);
    try {
      const previous = this.api.token;
      const signed = await this.api.signIn(email, authSecret(keys.authKey));
      if (expectedUserId !== undefined && signed.userId !== expectedUserId) {
        await this.api.signOut().catch(() => {});
        this.api.token = previous;
        throw new Error("that master password opens a different account; sign out first");
      }
      return { session: await this.remember(signed.token, signed.userId, signed.email || email), keys, kdf };
    } catch (error) {
      wipe(keys.authKey, keys.wrapKey);
      if (error instanceof ApiError && error.status === 401) throw new Error("the email or master password is wrong");
      throw error;
    }
  }

  async restore(): Promise<StoredSession | null> {
    const stored = parseStored(await this.secrets.get(SESSION_SECRET));
    if (!stored || stored.server !== this.api.server) return null;
    this.api.token = stored.token;
    return stored;
  }

  async refresh(): Promise<SessionInfo | null> {
    if (!this.api.token) return null;
    try {
      const info = await this.api.session();
      if (!info) await this.forget();
      return info;
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        await this.forget();
        return null;
      }
      throw error;
    }
  }

  async forget(): Promise<void> {
    this.api.token = null;
    await this.secrets.remove(SESSION_SECRET);
  }

  async signOut(): Promise<void> {
    try {
      if (this.api.token) await this.api.signOut();
    } catch {}
    await this.forget();
  }
}
