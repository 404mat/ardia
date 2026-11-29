import { programPayloadOf, type PluginProgramPayload } from "../../platform/plugins";
import { errorText } from "../../lib/errors";
import { settleInstall } from "./installWaiters";
import { consentListing, currentPlugins, usePlugins, type ConsentAsk } from "./store";

let scans = 0;

export const noteConsentScan = () => void (scans += 1);

export const CONSENT_CHANGED = "It changed while installing. Try again.";

const askedListing = (asked: ConsentAsk) => consentListing(currentPlugins(), asked.name, asked.hash);

export const stillAsked = (asked: ConsentAsk) => {
  const listing = askedListing(asked);
  return listing?.hash === asked.hash && (asked.folderId === undefined || listing.folderId === asked.folderId);
};

export function closeConsent(asked: ConsentAsk, reason: string) {
  if (currentPlugins().consent?.id !== asked.id) return;
  usePlugins.setState({ consent: null });
  settleInstall(asked.name, { ok: false, reason });
}

const readPayload = (name: string, folderId: string): Promise<PluginProgramPayload> =>
  Promise.resolve()
    .then(() => programPayloadOf(name, folderId))
    .catch((error: unknown) => ({ ok: false as const, reason: errorText(error) }));

const payloadMatches = (asked: ConsentAsk, read: PluginProgramPayload): read is Extract<PluginProgramPayload, { ok: true }> =>
  read.ok && read.approved === asked.hash && read.folderId === asked.folderId && PROGRAM_DIGEST.test(read.digest);

const PROGRAM_DIGEST = /^[0-9a-f]{64}$/;
const PAYLOAD_TRIES = 3;

export async function capturePayload(asked: ConsentAsk & { folderId: string }) {
  for (let tries = 0; tries < PAYLOAD_TRIES; tries++) {
    const scanned = scans;
    const read = await readPayload(asked.name, asked.folderId);
    if (currentPlugins().consent?.id !== asked.id) return;
    if (!stillAsked(asked)) return closeConsent(asked, CONSENT_CHANGED);
    if (!read.ok) return closeConsent(asked, `Ardia couldn't check its files: ${read.reason}`);
    if (!payloadMatches(asked, read)) return closeConsent(asked, CONSENT_CHANGED);
    if (scanned !== scans) continue;
    usePlugins.setState({ consent: { ...asked, payload: read.digest } });
    return;
  }
  closeConsent(asked, CONSENT_CHANGED);
}

export async function recheckPayload(asked: ConsentAsk) {
  if (!asked.folderId) return;
  const read = await readPayload(asked.name, asked.folderId);
  const now = currentPlugins().consent;
  if (now?.id !== asked.id || now.payload !== asked.payload) return;
  if (!payloadMatches(asked, read) || read.digest !== asked.payload) closeConsent(asked, CONSENT_CHANGED);
}
