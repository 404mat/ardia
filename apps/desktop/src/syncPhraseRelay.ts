import { asSecret, reveal, type Secret } from "@ardia/core";
import type { PhraseResult } from "../../browser/src/platform/sync";
import { invokeHost, type ArdiaHost } from "./host.ts";

export const PHRASE_RELAY_EVENT = "phraseRelay";
const TICKET = /^[0-9a-f]{32}$/;

export type RelayedPhraseResult = PhraseResult | { error: "unavailable" } | { error: "notSaved"; message: string };
type EnterHere = (folder: string, phrase: Secret<"syncPhrase">) => Promise<RelayedPhraseResult>;

const isRecord = (value: unknown): value is Record<string, unknown> => !!value && typeof value === "object" && !Array.isArray(value);

function settled(result: RelayedPhraseResult): RelayedPhraseResult {
  if ("ok" in result) return { ok: true };
  if (result.error === "wordCount") return { error: "wordCount", count: result.count };
  if (result.error === "unknownWord") return { error: "unknownWord", word: result.word };
  if (result.error === "notSaved") return { error: "notSaved", message: result.message };
  return { error: result.error };
}

export function relayedResultOf(value: unknown): RelayedPhraseResult {
  if (!isRecord(value)) return { error: "unavailable" };
  if (value.ok === true) return { ok: true };
  if (typeof value.error !== "string") return { error: "unavailable" };
  return settled(value as RelayedPhraseResult);
}

export async function relayRecoveryPhrase(host: ArdiaHost, folder: string, phrase: Secret<"syncPhrase">): Promise<RelayedPhraseResult> {
  return relayedResultOf(await invokeHost<unknown>("ArdiaSync.relayPhrase", { args: [folder, reveal(phrase)] }, host));
}

export function serveRelayedPhrases(host: ArdiaHost, enterHere: EnterHere, report: (error: unknown) => void): () => void {
  let stopped = false;
  const serve = async (ticket: string) => {
    let taken: unknown;
    try {
      taken = await invokeHost<unknown>("ArdiaSync.takeRelayedPhrase", { args: [ticket] }, host);
    } catch (error) {
      return report(error);
    }
    let result: RelayedPhraseResult = { error: "unavailable" };
    if (!stopped && isRecord(taken) && typeof taken.folder === "string" && typeof taken.phrase === "string") {
      const phrase = asSecret("syncPhrase", taken.phrase);
      result = await enterHere(taken.folder, phrase).catch((error: unknown) => {
        report(error);
        return { error: "unavailable" } as const;
      });
    }
    await invokeHost("ArdiaSync.settleRelayedPhrase", { args: [ticket, settled(result)] }, host).catch(report);
  };
  const stop = host.onEvent((module, event, payload) => {
    if (stopped || module !== "ArdiaSync" || event !== PHRASE_RELAY_EVENT || !isRecord(payload)) return;
    const { ticket } = payload;
    if (typeof ticket === "string" && TICKET.test(ticket)) void serve(ticket);
  });
  return () => {
    stopped = true;
    stop();
  };
}
