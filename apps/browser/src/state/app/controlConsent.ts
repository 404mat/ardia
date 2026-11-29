import { create } from "zustand";
import { CONTROL_CONSENT_KEYS, readControlConsent, writeControlConsent, type ControlConsentGrant, type ControlConsentKey, type ControlConsentRead } from "../../platform/controlConsent";

export { CONTROL_CONSENT_KEYS, type ControlConsentKey };

export type ControlGrant = Record<ControlConsentKey, boolean>;
export type ControlConsentBy = "user" | "app";
type ConsentRoute = ControlConsentBy | "lower";

type ConsentState = {
  granted: ControlGrant;
  available: boolean;
  store: string | null;
  recorded: boolean;
  reason: string | null;
  legacy: ControlConsentKey[];
};

const NONE: ControlGrant = { cliControl: false, allowJavaScriptFromAppleEvents: false };

export const useControlConsent = create<ConsentState>()(() => ({ granted: NONE, available: false, store: null, recorded: false, reason: null, legacy: [] }));

export const isControlConsentKey = (key: string): key is ControlConsentKey => (CONTROL_CONSENT_KEYS as readonly string[]).includes(key);

export function splitControlConsent<P extends Partial<Record<string, unknown>>>(patch: P): { open: P; gated: Partial<ControlGrant> | null } {
  const keys = Object.keys(patch).filter(isControlConsentKey);
  if (!keys.length) return { open: patch, gated: null };
  const open = { ...patch };
  for (const key of keys) delete open[key];
  return { open, gated: Object.fromEntries(keys.map((key) => [key, patch[key] === true])) };
}

export const controlConsentGranted = (key: ControlConsentKey) => useControlConsent.getState().granted[key];

export const controlConsentNeverRecorded = () => {
  const { available, recorded } = useControlConsent.getState();
  return available && !recorded;
};

export const appleEventsJavaScriptAllowed = (settings: { allowJavaScriptFromAppleEvents: boolean }) => settings.allowJavaScriptFromAppleEvents && controlConsentGranted("allowJavaScriptFromAppleEvents");

type Answer = ControlConsentRead | Promise<ControlConsentRead>;

const isPromise = (answer: Answer): answer is Promise<ControlConsentRead> => answer instanceof Promise;

function grantOf(read: unknown): ControlGrant | null {
  if (!read || typeof read !== "object") return null;
  const answer = read as Record<string, unknown>;
  if (answer.status !== "ok") return null;
  const values = CONTROL_CONSENT_KEYS.map((key) => answer[key]);
  if (!values.every((value) => typeof value === "boolean")) return null;
  return Object.fromEntries(CONTROL_CONSENT_KEYS.map((key, i) => [key, values[i]])) as ControlGrant;
}

const reasonOf = (read: unknown) => (read && typeof read === "object" && typeof (read as { reason?: unknown }).reason === "string" ? (read as { reason: string }).reason : "the consent store gave no answer");

export type ControlConsentOutcome = "unavailable" | "refused";
const outcomeListeners = new Set<(outcome: ControlConsentOutcome) => void>();

export function onControlConsentOutcome(listener: (outcome: ControlConsentOutcome) => void) {
  outcomeListeners.add(listener);
  return () => outcomeListeners.delete(listener);
}

function adopt(read: unknown): ControlGrant | null {
  const grant = grantOf(read);
  if (!grant) for (const listener of outcomeListeners) listener((read as { status?: unknown } | null)?.status === "refused" ? "refused" : "unavailable");
  if (grant) {
    const { store, recorded } = read as { store?: unknown; recorded?: unknown };
    useControlConsent.setState({ granted: grant, available: true, store: typeof store === "string" ? store : null, recorded: recorded !== false, reason: null });
  } else useControlConsent.setState({ granted: NONE, available: false, reason: reasonOf(read) });
  return grant;
}

let tail: Promise<void> | null = null;

function serialized(run: () => void | Promise<void>) {
  if (tail) {
    const next: Promise<void> = tail.then(run).catch(() => {}).then(() => {
      if (tail === next) tail = null;
    });
    tail = next;
    return;
  }
  const outcome = run();
  if (!(outcome instanceof Promise)) return;
  const next: Promise<void> = outcome.catch(() => {}).then(() => {
    if (tail === next) tail = null;
  });
  tail = next;
}

function settle(answer: Answer, then: (read: ControlConsentRead) => void): void | Promise<void> {
  if (isPromise(answer)) return answer.then(then, (error: unknown) => then({ status: "unavailable", reason: String(error) }));
  then(answer);
}

function confirmedFor(patch: Partial<ControlGrant>, grant: ControlGrant | null): Partial<ControlGrant> {
  return Object.fromEntries(Object.entries(patch).map(([key, wanted]) => [key, !!wanted && !!grant?.[key as ControlConsentKey]]));
}

let epoch = 0;

export function requestControlConsent(patch: Partial<ControlGrant>, by: ConsentRoute, apply: (confirmed: Partial<ControlGrant>) => void) {
  const keys = Object.keys(patch).filter(isControlConsentKey).filter((key) => by !== "lower" || patch[key] !== true);
  if (!keys.length) return;
  const wanted = Object.fromEntries(keys.map((key) => [key, patch[key] === true])) as Partial<ControlGrant>;
  epoch++;
  serialized(() => {
    if (by !== "user") {
      const raising = keys.filter((key) => wanted[key]);
      if (!raising.length) return void apply(wanted);
      return settle(readControlConsent(), (read) => apply(confirmedFor(wanted, adopt(read))));
    }
    return settle(writeControlConsent(wanted as ControlConsentGrant), (read) => apply(confirmedFor(wanted, adopt(read))));
  });
}

let recheck: Promise<void> | null = null;

export function recheckControlConsent(keys: readonly ControlConsentKey[], lower: (denied: ControlConsentKey[]) => void) {
  if (recheck) return;
  const decide = (read: unknown) => {
    const grant = adopt(read);
    const denied = keys.filter((key) => !grant?.[key]);
    if (denied.length) lower(denied);
  };
  const answer = readControlConsent();
  if (!isPromise(answer)) return decide(answer);
  const pending: Promise<void> = answer.then(decide, (error: unknown) => decide({ status: "unavailable", reason: String(error) })).finally(() => {
    if (recheck === pending) recheck = null;
  });
  recheck = pending;
}

type LaunchGate = { settings: Record<ControlConsentKey, boolean>; legacy: ControlConsentKey[]; unconfirmed: ControlConsentKey[] };

const launchListeners = new Set<(granted: Partial<ControlGrant>) => void>();

export function onControlConsentLoaded(listener: (granted: Partial<ControlGrant>) => void) {
  launchListeners.add(listener);
  return () => launchListeners.delete(listener);
}

function gateFor(saved: Record<ControlConsentKey, boolean>, grant: ControlGrant | null): LaunchGate {
  const wanted = CONTROL_CONSENT_KEYS.filter((key) => saved[key] === true);
  const settings = Object.fromEntries(CONTROL_CONSENT_KEYS.map((key) => [key, saved[key] === true && !!grant?.[key]])) as Record<ControlConsentKey, boolean>;
  const missing = wanted.filter((key) => !grant?.[key]);
  return { settings, legacy: grant ? missing : [], unconfirmed: grant ? [] : missing };
}

export function controlConsentAtLaunch(saved: Record<ControlConsentKey, boolean>): LaunchGate {
  const launch = ++epoch;
  const hints = CONTROL_CONSENT_KEYS.filter((key) => saved[key] === true);
  const answer = readControlConsent();
  if (isPromise(answer)) {
    useControlConsent.setState({ granted: NONE, available: false, reason: "the consent store is still loading", legacy: [] });
    void answer.then(
      (read) => {
        if (launch !== epoch) return;
        const gate = gateFor(Object.fromEntries(CONTROL_CONSENT_KEYS.map((key) => [key, hints.includes(key)])) as Record<ControlConsentKey, boolean>, adopt(read));
        useControlConsent.setState({ legacy: gate.legacy });
        const raised = Object.fromEntries(CONTROL_CONSENT_KEYS.filter((key) => gate.settings[key]).map((key) => [key, true]));
        if (Object.keys(raised).length) for (const listener of launchListeners) listener(raised);
      },
      (error: unknown) => launch === epoch && adopt({ status: "unavailable", reason: String(error) }),
    );
    return { settings: { cliControl: false, allowJavaScriptFromAppleEvents: false }, legacy: [], unconfirmed: hints };
  }
  const gate = gateFor(saved, adopt(answer));
  useControlConsent.setState({ legacy: gate.legacy });
  return gate;
}

export function takeLegacyControlConsent(): ControlConsentKey[] {
  const { legacy } = useControlConsent.getState();
  if (legacy.length) useControlConsent.setState({ legacy: [] });
  return legacy;
}
