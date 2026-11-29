import { PLATFORM_FEATURES } from "../../lib/platformFeatures";
import { useBrowser } from "../browser/store";
import { consentToken, type ConsentToken } from "../telemetry/choice";
import { notePlugin } from "../telemetry/pluginCounts";

export const ACT_LEASE_DEFAULT_S = 60;
export const ACT_LEASE_MAX_S = 300;
export const ACT_LEASES_PER_PLUGIN = 8;
export const ACT_LEASES_MAX = 64;
const CONFIRM_MS = 2000;
const REPUSH_FIRST_MS = 500;
const REPUSH_MAX_MS = 30_000;

export type ActLeaseOwner = { plugin: string; run: number };
export type ActLeaseRefusal = "noTab" | "tooMany" | "unconfirmed" | "ended";
export type ActLeaseGrant = { ok: true; lease: string; until: number } | { ok: false; reason: ActLeaseRefusal };
export type PluginActingListener = (tabs: ReadonlySet<string>) => Promise<boolean> | boolean | void;
type Timer = ReturnType<typeof setTimeout>;
type Lease = { id: string; plugin: string; run: number; tabId: string; granted: boolean; until: number; timer: Timer | null };
type Listener = { listener: PluginActingListener; confirms: boolean };

const leases = new Map<string, Lease>();
const listeners = new Set<Listener>();
let leaseCount = 0;
let pushChain: Promise<unknown> = Promise.resolve();
let repushTimer: Timer | undefined;
let attempts = 0;
let watchingTabs = false;
let timers = { now: () => Date.now(), setTimeout: (fn: () => void, ms: number): Timer => setTimeout(fn, ms), clearTimeout: (t: Timer) => clearTimeout(t) };

export const actingTimersForTests = (next: typeof timers) => void (timers = next);

export const pluginActingTabs = (): Set<string> => new Set([...leases.values()].map((lease) => lease.tabId));

export const pluginActingOn = (tabId: string | null | undefined): boolean => !!tabId && [...leases.values()].some((lease) => lease.tabId === tabId);

export function onPluginActing(listener: PluginActingListener, options: { confirms?: boolean } = {}): () => void {
  const entry = { listener, confirms: options.confirms === true };
  listeners.add(entry);
  return () => void listeners.delete(entry);
}

export function actLeaseLive(id: string, owner?: ActLeaseOwner): boolean {
  const lease = leases.get(id);
  if (!lease?.granted || lease.until <= timers.now()) return false;
  return !owner || (lease.plugin === owner.plugin && lease.run === owner.run);
}

const confirmers = () => [...listeners].filter((entry) => entry.confirms).length;

function within<T>(answer: Promise<T>, ms: number, fallback: T): Promise<T> {
  return new Promise<T>((resolve) => {
    const timer = timers.setTimeout(() => resolve(fallback), ms);
    answer.then(
      (value) => (timers.clearTimeout(timer), resolve(value)),
      () => (timers.clearTimeout(timer), resolve(fallback)),
    );
  });
}

async function tell(tabs: ReadonlySet<string>): Promise<boolean> {
  const answers = [...listeners].map(({ listener, confirms }) => {
    let answer: ReturnType<PluginActingListener>;
    try {
      answer = listener(tabs);
    } catch {
      return Promise.resolve(!confirms);
    }
    return within(Promise.resolve(answer).then((value) => value !== false), CONFIRM_MS, false);
  });
  return (await Promise.all(answers)).every(Boolean);
}

function push(): Promise<boolean> {
  const pushed = pushChain.then(() => tell(pluginActingTabs()));
  pushChain = pushed.catch(() => false);
  return pushed;
}

function settle(): Promise<boolean> {
  timers.clearTimeout(repushTimer as Timer);
  repushTimer = undefined;
  return push().then((confirmed) => {
    if (confirmed) attempts = 0;
    else {
      const delay = Math.min(REPUSH_FIRST_MS * 2 ** attempts, REPUSH_MAX_MS);
      attempts += 1;
      repushTimer = timers.setTimeout(() => void settle(), delay);
    }
    return confirmed;
  });
}

function drop(id: string): Lease | null {
  const lease = leases.get(id);
  if (!lease) return null;
  if (lease.timer !== null) timers.clearTimeout(lease.timer);
  leases.delete(id);
  return lease;
}

function dropWhere(match: (lease: Lease) => boolean): number {
  let dropped = 0;
  for (const lease of [...leases.values()]) if (match(lease) && drop(lease.id)) dropped += 1;
  return dropped;
}

function watchTabs() {
  if (watchingTabs) return;
  watchingTabs = true;
  useBrowser.subscribeTo(["tabs"], (s) => {
    if (leases.size && dropWhere((lease) => !s.tabs[lease.tabId])) void settle();
  });
}

const refuse = (reason: ActLeaseRefusal, consent: ConsentToken | null): ActLeaseGrant => (notePlugin("plugin_act_lease_refusals", consent), { ok: false, reason });

export async function acquireActLease(owner: ActLeaseOwner, tabId: string, options: { seconds?: number; stillLive?: () => boolean } = {}): Promise<ActLeaseGrant> {
  const consent = consentToken();
  const stillLive = options.stillLive ?? (() => true);
  if (typeof tabId !== "string" || !useBrowser.getState().tabs[tabId]) return refuse("noTab", consent);
  if (!stillLive()) return refuse("ended", consent);
  const mine = [...leases.values()].filter((lease) => lease.plugin === owner.plugin).length;
  if (leases.size >= ACT_LEASES_MAX || mine >= ACT_LEASES_PER_PLUGIN) return refuse("tooMany", consent);
  if (PLATFORM_FEATURES.systemPasswordManagers && confirmers() === 0) return refuse("unconfirmed", consent);
  const seconds = Math.min(Math.max(Math.floor(options.seconds ?? ACT_LEASE_DEFAULT_S), 1), ACT_LEASE_MAX_S);
  const lease: Lease = { id: `act-${++leaseCount}`, plugin: owner.plugin, run: owner.run, tabId, granted: false, until: 0, timer: null };
  leases.set(lease.id, lease);
  watchTabs();
  const confirmed = await push();
  if (leases.get(lease.id) !== lease) return refuse("ended", consent);
  if (!confirmed || !stillLive() || !useBrowser.getState().tabs[tabId]) {
    drop(lease.id);
    void settle();
    return refuse(confirmed ? "ended" : "unconfirmed", consent);
  }
  lease.granted = true;
  lease.until = timers.now() + seconds * 1000;
  lease.timer = timers.setTimeout(() => {
    if (drop(lease.id)) void settle();
  }, seconds * 1000);
  notePlugin("plugin_act_leases", consent);
  return { ok: true, lease: lease.id, until: lease.until };
}

export function releaseActLease(id: string, owner?: ActLeaseOwner): Promise<boolean> {
  const lease = leases.get(id);
  if (!lease || (owner && (lease.plugin !== owner.plugin || lease.run !== owner.run))) return Promise.resolve(false);
  drop(id);
  return settle().then(() => true);
}

export function releaseActLeasesOf(plugin: string): Promise<boolean> {
  return dropWhere((lease) => lease.plugin === plugin) ? settle() : Promise.resolve(true);
}

export function releaseAllActLeases(): Promise<boolean> {
  return dropWhere(() => true) ? settle() : Promise.resolve(true);
}
