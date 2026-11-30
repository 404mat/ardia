import { PLATFORM_FEATURES } from "../../lib/platformFeatures";
import { useBrowser, type BrowserState } from "../browser/store";
import { isEligibleTab } from "../automation/automationWindows";
import { consentToken, type ConsentToken } from "../telemetry/choice";
import { notePlugin } from "../telemetry/pluginCounts";

export const ACT_LEASE_DEFAULT_S = 60;
export const ACT_LEASE_MAX_S = 300;
export const ACT_LEASES_PER_PLUGIN = 8;
export const ACT_LEASES_MAX = 64;
export const ACT_CONFIRM_MS = 2000;
const REPUSH_FIRST_MS = 500;
const REPUSH_MAX_MS = 30_000;

export type ActLeaseOwner = { plugin: string; run: number };
export type ActLeaseRefusal = "noTab" | "tooMany" | "unconfirmed" | "ended" | "panelOpen";
export type ActLeaseGrant = { ok: true; lease: string; until: number } | { ok: false; reason: ActLeaseRefusal };
export type ActingAck = { ok: boolean; busy?: readonly string[] };
type ListenerAnswer = ActingAck | boolean | void;
export type PluginActingListener = (tabs: ReadonlySet<string>) => Promise<ListenerAnswer> | ListenerAnswer;
type Timer = ReturnType<typeof setTimeout>;
type Lease = { id: string; plugin: string; run: number; tabId: string; granted: boolean; until: number; timer: Timer | null };
type Listener = { listener: PluginActingListener; confirms: boolean };
type Outcome = { ok: boolean; busy: ReadonlySet<string> };
type Waiter = { version: number; done: (outcome: Outcome) => void };

const FAILED: Outcome = { ok: false, busy: new Set() };
const CONFIRMED: Outcome = { ok: true, busy: new Set() };

const leases = new Map<string, Lease>();
const listeners = new Set<Listener>();
const waiters = new Set<Waiter>();
let leaseCount = 0;
let version = 0;
let sentVersion = 0;
let pumping = false;
let repushTimer: Timer | null = null;
let attempts = 0;
let watchingTabs = false;
let timers = { now: () => Date.now(), setTimeout: (fn: () => void, ms: number): Timer => setTimeout(fn, ms), clearTimeout: (t: Timer) => clearTimeout(t) };

export const actingTimersForTests = (next: typeof timers) => void (timers = next);

export const actRepushScheduled = (): boolean => repushTimer !== null;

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

const actable = (s: Pick<BrowserState, "windows" | "tabs" | "peeks">, tabId: string) => Object.hasOwn(s.tabs, tabId) && isEligibleTab(s, tabId);

function within<T>(answer: Promise<T>, ms: number, fallback: T): Promise<T> {
  return new Promise<T>((resolve) => {
    const timer = timers.setTimeout(() => resolve(fallback), ms);
    answer.then(
      (value) => (timers.clearTimeout(timer), resolve(value)),
      () => (timers.clearTimeout(timer), resolve(fallback)),
    );
  });
}

function outcomeOf(value: ListenerAnswer): Outcome {
  if (value === false) return FAILED;
  if (!value || value === true) return CONFIRMED;
  if (value.ok !== true) return FAILED;
  const busy = Array.isArray(value.busy) ? value.busy.filter((tab): tab is string => typeof tab === "string") : [];
  return { ok: true, busy: new Set(busy) };
}

async function tell(tabs: ReadonlySet<string>): Promise<Outcome> {
  const answers = [...listeners].map(({ listener, confirms }) => {
    let answer: ReturnType<PluginActingListener>;
    try {
      answer = listener(tabs);
    } catch {
      return Promise.resolve(confirms ? FAILED : CONFIRMED);
    }
    return within(Promise.resolve(answer).then(outcomeOf), ACT_CONFIRM_MS, FAILED);
  });
  const outcomes = await Promise.all(answers);
  return { ok: outcomes.every((o) => o.ok), busy: new Set(outcomes.flatMap((o) => [...o.busy])) };
}

function cancelRetry() {
  if (repushTimer !== null) timers.clearTimeout(repushTimer);
  repushTimer = null;
}

function scheduleRetry() {
  cancelRetry();
  const delay = Math.min(REPUSH_FIRST_MS * 2 ** attempts, REPUSH_MAX_MS);
  attempts += 1;
  repushTimer = timers.setTimeout(() => {
    repushTimer = null;
    void sync();
  }, delay);
}

async function pump() {
  if (pumping) return;
  pumping = true;
  let last: Outcome = CONFIRMED;
  try {
    while (sentVersion < version) {
      const sending = version;
      last = await tell(pluginActingTabs());
      sentVersion = sending;
      for (const waiter of [...waiters]) if (waiter.version <= sending) waiter.done(last);
    }
  } finally {
    pumping = false;
  }
  if (last.ok) {
    attempts = 0;
    cancelRetry();
  } else scheduleRetry();
}

function sync(startedAt = timers.now()): Promise<Outcome> {
  const wanted = ++version;
  const answered = new Promise<Outcome>((resolve) => {
    let timer: Timer | null = null;
    const waiter: Waiter = {
      version: wanted,
      done: (outcome) => {
        if (!waiters.delete(waiter)) return;
        if (timer !== null) timers.clearTimeout(timer);
        resolve(outcome);
      },
    };
    waiters.add(waiter);
    timer = timers.setTimeout(() => waiter.done(FAILED), Math.max(0, startedAt + ACT_CONFIRM_MS - timers.now()));
  });
  void pump();
  return answered;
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
  useBrowser.subscribeTo(["tabs", "windows", "peeks"], (s) => {
    if (leases.size && dropWhere((lease) => !actable(s, lease.tabId))) void sync();
  });
}

const refuse = (reason: ActLeaseRefusal, consent: ConsentToken | null): ActLeaseGrant => (notePlugin("plugin_act_lease_refusals", consent), { ok: false, reason });

export const noteActLeaseRefused = (consent: ConsentToken | null) => void notePlugin("plugin_act_lease_refusals", consent);

export async function acquireActLease(owner: ActLeaseOwner, tabId: string, options: { seconds?: number; stillLive?: () => boolean } = {}): Promise<ActLeaseGrant> {
  const startedAt = timers.now();
  const consent = consentToken();
  const stillLive = options.stillLive ?? (() => true);
  if (typeof tabId !== "string" || !actable(useBrowser.getState(), tabId)) return refuse("noTab", consent);
  if (!stillLive()) return refuse("ended", consent);
  const mine = [...leases.values()].filter((lease) => lease.plugin === owner.plugin).length;
  if (leases.size >= ACT_LEASES_MAX || mine >= ACT_LEASES_PER_PLUGIN) return refuse("tooMany", consent);
  if (PLATFORM_FEATURES.systemPasswordManagers && confirmers() === 0) return refuse("unconfirmed", consent);
  const seconds = Math.min(Math.max(Math.floor(options.seconds ?? ACT_LEASE_DEFAULT_S), 1), ACT_LEASE_MAX_S);
  const lease: Lease = { id: `act-${++leaseCount}`, plugin: owner.plugin, run: owner.run, tabId, granted: false, until: 0, timer: null };
  leases.set(lease.id, lease);
  watchTabs();
  const outcome = await sync(startedAt);
  if (leases.get(lease.id) !== lease) return refuse(actable(useBrowser.getState(), tabId) ? "ended" : "noTab", consent);
  const reason: ActLeaseRefusal | null = !outcome.ok
    ? "unconfirmed"
    : !stillLive()
      ? "ended"
      : !actable(useBrowser.getState(), tabId)
        ? "noTab"
        : outcome.busy.has(tabId)
          ? "panelOpen"
          : null;
  if (reason) {
    drop(lease.id);
    void sync();
    return refuse(reason, consent);
  }
  lease.granted = true;
  lease.until = timers.now() + seconds * 1000;
  lease.timer = timers.setTimeout(() => {
    if (drop(lease.id)) void sync();
  }, seconds * 1000);
  notePlugin("plugin_act_leases", consent);
  return { ok: true, lease: lease.id, until: lease.until };
}

export function releaseActLease(id: string, owner: ActLeaseOwner): Promise<boolean> {
  const lease = leases.get(id);
  if (!lease || lease.plugin !== owner.plugin || lease.run !== owner.run) return Promise.resolve(false);
  drop(id);
  return sync().then(() => true);
}

export function releaseActLeasesOf(plugin: string): Promise<boolean> {
  return dropWhere((lease) => lease.plugin === plugin) ? sync().then((o) => o.ok) : Promise.resolve(true);
}

export function releaseAllActLeases(): Promise<boolean> {
  return dropWhere(() => true) ? sync().then((o) => o.ok) : Promise.resolve(true);
}
