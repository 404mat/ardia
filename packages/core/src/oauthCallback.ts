import type { Secret } from "./secret.ts";

export const OAUTH_CALLBACK_URL = "http://127.0.0.1:53682/ardia-oauth";

export type OAuthCallbackFields = { state: string | null; code: string | null; error: string | null };
export type OAuthCallback = { state: string | null; code: Secret<"oauthToken"> | null; error: string | null };

const CALLBACK_ADDRESS = /^https?:\/\/127\.0\.0\.1:53682\/ardia-oauth(?:[?#]|$)/i;
const STATE = /^[A-Za-z0-9._~-]{1,256}$/;
const CODE = /^[\x21-\x7e]{1,4096}$/;
const ERROR = /^[A-Za-z0-9._-]{1,128}$/;
const FIELDS = ["state", "code", "error"] as const;

type Field = (typeof FIELDS)[number];

const shaped = (value: unknown, shape: RegExp): string | null => (typeof value === "string" && shape.test(value) ? value : null);

const fieldsOf = (fields: Partial<Record<Field, unknown>>): OAuthCallbackFields => ({
  state: shaped(fields.state, STATE),
  code: shaped(fields.code, CODE),
  error: shaped(fields.error, ERROR),
});

export function oauthCallbackFields(data: unknown): OAuthCallbackFields | null {
  if (!data || typeof data !== "object" || Array.isArray(data)) return null;
  const { state, code, error } = data as Record<string, unknown>;
  return fieldsOf({ state, code, error });
}

export const isOAuthCallbackUrl = (url: string): boolean => CALLBACK_ADDRESS.test(url);

const decoded = (text: string): string | null => {
  try {
    return decodeURIComponent(text.replace(/\+/g, " "));
  } catch {
    return null;
  }
};

export function oauthCallbackFieldsFromUrl(url: string): OAuthCallbackFields | null {
  if (!isOAuthCallbackUrl(url)) return null;
  const search = url.split("#")[0]!.split("?")[1] ?? "";
  const fields: Partial<Record<Field, unknown>> = {};
  const seen = new Set<Field>();
  for (const pair of search.split("&")) {
    const split = pair.indexOf("=");
    const key = decoded(split < 0 ? pair : pair.slice(0, split));
    const field = FIELDS.find((name) => name === key);
    if (!field) continue;
    if (seen.has(field)) {
      fields[field] = null;
      continue;
    }
    seen.add(field);
    fields[field] = split < 0 ? null : decoded(pair.slice(split + 1));
  }
  return fieldsOf(fields);
}
