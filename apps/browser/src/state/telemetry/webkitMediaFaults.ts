import type { MediaFault } from "../../platform/media";

export const MEDIA_FAULT_REASONS = [
  ...(["widevine", "playready", "fairplay", "other"] as const).flatMap((system) =>
    (["granted", "refused_not_supported", "refused_security", "refused_not_allowed", "refused_other"] as const).map((answer) => `eme_${system}_${answer}`),
  ),
  ...(["widevine", "playready", "fairplay", "other"] as const).flatMap((system) => (["supported", "unsupported"] as const).map((answer) => `eme_${system}_legacy_${answer}`)),
  ...(["unknown", "client", "service", "output", "hardware_change", "domain"] as const).map((code) => `eme_legacy_key_error_${code}`),
  "media_error_aborted",
  "media_error_network",
  "media_error_decode",
  "media_error_src_not_supported",
  "play_rejected_not_allowed",
  "play_rejected_not_supported",
  "play_rejected_abort",
  "play_rejected_other",
];

type Counts = { reasons: Map<string, number>; muted: number; blockerActive: number };
type Tally = { all: Counts; canal: Counts };

const known = new Set(MEDIA_FAULT_REASONS);
const counts = (): Counts => ({ reasons: new Map(), muted: 0, blockerActive: 0 });
const empty = (): Tally => ({ all: counts(), canal: counts() });

let pending = empty();
const session = empty();

function add(into: Counts, reason: string, fault: MediaFault) {
  into.reasons.set(reason, (into.reasons.get(reason) ?? 0) + 1);
  if (fault.muted === true) into.muted++;
  if (fault.blockerActive === true) into.blockerActive++;
}

export function noteWebKitMediaFault(fault: MediaFault) {
  if (typeof fault?.reason !== "string" || !known.has(fault.reason)) return;
  for (const tally of [pending, session]) {
    add(tally.all, fault.reason, fault);
    if (fault.family === "canal") add(tally.canal, fault.reason, fault);
  }
}

const keys = (tally: Tally, withCanal: boolean) => {
  const out: Record<string, number> = {};
  const { all, canal } = tally;
  for (const reason of MEDIA_FAULT_REASONS) if (all.reasons.has(reason)) out[`webkit_fault_${reason}`] = all.reasons.get(reason)!;
  if (all.muted) out.webkit_faults_muted = all.muted;
  if (all.blockerActive) out.webkit_faults_blocker_active = all.blockerActive;
  if (!withCanal) return out;
  for (const reason of MEDIA_FAULT_REASONS) if (canal.reasons.has(reason)) out[`canal_fault_${reason}`] = canal.reasons.get(reason)!;
  if (canal.blockerActive) out.canal_faults_blocker_active = canal.blockerActive;
  return out;
};

export function takeWebKitMediaFaultCounts() {
  const taken = keys(pending, true);
  pending = empty();
  return taken;
}

export function webKitMediaFaultsLine() {
  const total = keys(session, false);
  const parts = Object.entries(total).map(([key, count]) => `${key.replace(/^webkit_faults?_/, "")} ${count}`);
  return `WebKit media faults this session: ${parts.length ? parts.join(", ") : "none"}`;
}
