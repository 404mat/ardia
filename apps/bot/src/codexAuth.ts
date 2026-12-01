import { readFile, rename, writeFile } from "node:fs/promises";
import type { BotConfig } from "./config.js";

const OPENAI_TOKEN_URL = "https://auth.openai.com/oauth/token";
const CODEX_CLIENT_ID = "app_EMoamEEZ73f0CkXaXp7hrann";
const REFRESH_WINDOW_MS = 5 * 60 * 1000;

export interface CodexCredentials {
  accessToken: string;
  refreshToken?: string;
  accountId?: string;
  expiresAtMs?: number;
}

interface RawCodexAuth {
  access_token?: string;
  refresh_token?: string;
  account_id?: string;
  expired?: string;
  expires_at?: number;
  tokens?: {
    access_token?: string;
    refresh_token?: string;
    account_id?: string;
  };
}

interface JwtPayload {
  exp?: number;
  "https://api.openai.com/auth"?: {
    chatgpt_account_id?: string;
  };
}

export function decodeJwtPayload(token: string): JwtPayload | undefined {
  const parts = token.split(".");
  if (parts.length !== 3 || !parts[1]) return undefined;
  try {
    const normalized = parts[1].replace(/-/g, "+").replace(/_/g, "/");
    const padded = normalized + "=".repeat((4 - (normalized.length % 4)) % 4);
    return JSON.parse(Buffer.from(padded, "base64").toString("utf8")) as JwtPayload;
  } catch {
    return undefined;
  }
}

export function parseCodexAuthPayload(raw: string): CodexCredentials {
  let text = raw.trim();
  if (!text.startsWith("{")) {
    text = Buffer.from(text, "base64").toString("utf8").trim();
  }
  const parsed = JSON.parse(text) as RawCodexAuth;
  const accessToken = parsed.access_token || parsed.tokens?.access_token;
  if (!accessToken) {
    throw new Error("Codex auth payload is missing access_token");
  }
  const refreshToken = parsed.refresh_token || parsed.tokens?.refresh_token;
  const jwt = decodeJwtPayload(accessToken);
  const accountId =
    parsed.account_id ||
    parsed.tokens?.account_id ||
    jwt?.["https://api.openai.com/auth"]?.chatgpt_account_id;

  let expiresAtMs: number | undefined;
  if (typeof parsed.expires_at === "number" && Number.isFinite(parsed.expires_at)) {
    expiresAtMs = parsed.expires_at > 1e12 ? parsed.expires_at : parsed.expires_at * 1000;
  } else if (parsed.expired) {
    const parsedTime = Date.parse(parsed.expired);
    if (Number.isFinite(parsedTime)) {
      expiresAtMs = parsedTime;
    }
  } else if (typeof jwt?.exp === "number") {
    expiresAtMs = jwt.exp * 1000;
  }

  return {
    accessToken,
    refreshToken,
    accountId,
    expiresAtMs,
  };
}

export class CodexAuthManager {
  private credentials: CodexCredentials | undefined;
  private refreshInFlight: Promise<CodexCredentials> | undefined;
  private readonly config: BotConfig;
  private readonly fetchImpl: typeof fetch;

  constructor(config: BotConfig, fetchImpl: typeof fetch = fetch) {
    this.config = config;
    this.fetchImpl = fetchImpl;
  }

  async getCredentials(forceRefresh = false): Promise<CodexCredentials> {
    if (!this.credentials) {
      this.credentials = await this.loadInitialCredentials();
    }

    if (forceRefresh || this.needsRefresh(this.credentials)) {
      if (!this.credentials.refreshToken) {
        if (forceRefresh) {
          throw new Error("Codex access token was rejected and no refresh_token is configured");
        }
        return this.credentials;
      }
      return this.refresh(this.credentials);
    }

    return this.credentials;
  }

  private needsRefresh(creds: CodexCredentials): boolean {
    if (!creds.expiresAtMs) return false;
    return Date.now() + REFRESH_WINDOW_MS >= creds.expiresAtMs;
  }

  private async loadInitialCredentials(): Promise<CodexCredentials> {
    if (this.config.codexAuthJson) {
      return parseCodexAuthPayload(this.config.codexAuthJson);
    }
    if (this.config.codexAuthFile) {
      const content = await readFile(this.config.codexAuthFile, "utf8");
      return parseCodexAuthPayload(content);
    }
    if (this.config.codexToken) {
      const jwt = decodeJwtPayload(this.config.codexToken);
      return {
        accessToken: this.config.codexToken,
        refreshToken: this.config.codexRefreshToken,
        accountId:
          this.config.codexAccountId ||
          jwt?.["https://api.openai.com/auth"]?.chatgpt_account_id,
        expiresAtMs: typeof jwt?.exp === "number" ? jwt.exp * 1000 : undefined,
      };
    }
    throw new Error(
      "Production codex inference requires CODEX_AUTH_JSON, CODEX_AUTH_FILE, or CODEX_TOKEN",
    );
  }

  private async refresh(current: CodexCredentials): Promise<CodexCredentials> {
    if (this.refreshInFlight) {
      return this.refreshInFlight;
    }

    const task = (async () => {
      const body = new URLSearchParams({
        grant_type: "refresh_token",
        refresh_token: current.refreshToken!,
        client_id: CODEX_CLIENT_ID,
      });

      const response = await this.fetchImpl(OPENAI_TOKEN_URL, {
        method: "POST",
        headers: {
          "Content-Type": "application/x-www-form-urlencoded",
          Accept: "application/json",
        },
        body,
      });

      if (!response.ok) {
        const text = await response.text().catch(() => "");
        throw new Error(`Codex token refresh failed (${response.status}): ${text.slice(0, 200)}`);
      }

      const data = (await response.json()) as {
        access_token?: string;
        refresh_token?: string;
        expires_in?: number;
      };

      if (!data.access_token) {
        throw new Error("Codex token refresh response missing access_token");
      }

      const jwt = decodeJwtPayload(data.access_token);
      const next: CodexCredentials = {
        accessToken: data.access_token,
        refreshToken: data.refresh_token || current.refreshToken,
        accountId:
          current.accountId ||
          jwt?.["https://api.openai.com/auth"]?.chatgpt_account_id,
        expiresAtMs:
          typeof data.expires_in === "number"
            ? Date.now() + data.expires_in * 1000
            : typeof jwt?.exp === "number"
              ? jwt.exp * 1000
              : undefined,
      };

      this.credentials = next;
      await this.persistIfFileBacked(next);
      return next;
    })();

    this.refreshInFlight = task;
    try {
      return await task;
    } finally {
      this.refreshInFlight = undefined;
    }
  }

  private async persistIfFileBacked(creds: CodexCredentials): Promise<void> {
    if (!this.config.codexAuthFile) return;
    try {
      const existingRaw = await readFile(this.config.codexAuthFile, "utf8");
      const existing = JSON.parse(existingRaw) as Record<string, unknown>;
      if (existing.tokens && typeof existing.tokens === "object") {
        const tokens = existing.tokens as Record<string, unknown>;
        tokens.access_token = creds.accessToken;
        if (creds.refreshToken) tokens.refresh_token = creds.refreshToken;
        if (creds.accountId) tokens.account_id = creds.accountId;
      } else {
        existing.access_token = creds.accessToken;
        if (creds.refreshToken) existing.refresh_token = creds.refreshToken;
        if (creds.accountId) existing.account_id = creds.accountId;
        if (creds.expiresAtMs) existing.expired = new Date(creds.expiresAtMs).toISOString();
      }
      existing.last_refresh = new Date().toISOString();
      const tmpPath = `${this.config.codexAuthFile}.tmp`;
      await writeFile(tmpPath, JSON.stringify(existing, null, 2), { mode: 0o600 });
      await rename(tmpPath, this.config.codexAuthFile);
    } catch {
      return;
    }
  }
}
