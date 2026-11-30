import { asSecret, isOAuthCallbackUrl, oauthCallbackFieldsFromUrl, type OAuthCallback } from "@ardia/core";

const consumers = new Map<string, (callback: OAuthCallback) => void>();

export function consumeOAuthCallbacks(tabId: string, consume: (callback: OAuthCallback) => void): () => void {
  consumers.set(tabId, consume);
  return () => {
    if (consumers.get(tabId) === consume) consumers.delete(tabId);
  };
}

export function deliverOAuthCallback(tabId: string, callback: OAuthCallback | null): boolean {
  const consume = consumers.get(tabId);
  if (!consume || !callback) return false;
  consume(callback);
  return true;
}

export function consumedCallbackUrl(tabId: string, ...urls: (string | null | undefined)[]): boolean {
  const reported = urls.find((url): url is string => !!url && isOAuthCallbackUrl(url));
  if (reported === undefined) return false;
  const fields = oauthCallbackFieldsFromUrl(reported);
  if (fields) deliverOAuthCallback(tabId, { state: fields.state, error: fields.error, code: fields.code === null ? null : asSecret("oauthToken", fields.code) });
  return true;
}
