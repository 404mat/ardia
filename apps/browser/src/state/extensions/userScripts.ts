import { installExtension, listExtensions, reloadExtension, uninstallExtension, type InstalledExtension } from "../../platform/extensions";
import {
  onUserScriptsChange,
  readUserScripts,
  readUserScriptsStatus,
  watchUserScripts,
  writeUserScriptsStatus,
  type UserScriptsFolder,
} from "../../platform/userScripts";
import { useBrowser, type BrowserState } from "../browser/store";
import { engineProfile, isIncognitoProfile } from "../browser/model";
import { parseSaved, unchanged, versionedJson, type Migrations } from "../../lib/savedDocument";
import { errorText } from "../../lib/errors";
import { singleFlight, type Flight } from "../../lib/singleFlight";
import { onProfilesOpened, profileOpened } from "../profiles/profileLoading";
import { consentToken } from "../telemetry/client";
import type { ConsentToken } from "../telemetry/choice";
import { warnFor } from "../telemetry/logs";
import { noteScriptsUnloaded } from "../telemetry/cliCounts";
import { programControlOn } from "../app/programControlSetting";
import { noteUserScriptsLoaded as noteLoaded, useUserScriptsActive } from "./userScriptsActive";

type ScriptsOutcome = { ok: true } | { disabled: true } | { removed: true } | { error: string };
type Status = { generation: number; profiles: Record<string, ScriptsOutcome> };

const enabled = () => programControlOn(useBrowser.getState());

let knownPath: string | null = null;
let offEpoch = 0;

function scriptsTargets(s: Pick<BrowserState, "profileOrder" | "profiles">): Map<string, string[]> {
  const targets = new Map<string, string[]>();
  const taken = new Map<string, number>();
  for (const id of s.profileOrder) {
    const profile = s.profiles[id];
    if (!profile || isIncognitoProfile(id)) continue;
    const base = profile.name.trim() || id;
    const seen = (taken.get(base) ?? 0) + 1;
    taken.set(base, seen);
    const name = seen === 1 ? base : `${base} (${seen})`;
    const engine = engineProfile(s, id);
    targets.set(engine, [...(targets.get(engine) ?? []), name]);
  }
  return targets;
}

const targetsKey = (targets: Map<string, string[]>) => JSON.stringify([...targets]);

const openedTargets = (targets: Map<string, string[]>) => new Map([...targets].filter(([engine]) => profileOpened(engine)));

const withoutPrivate = (path: string) => path.replace(/^\/private(?=\/(tmp|var|etc)\/)/, "");
const loadedFrom = (ext: InstalledExtension, path: string) => !!ext.path && withoutPrivate(ext.path) === withoutPrivate(path);
const SCRIPTS_COPY = /\/Scripts\/extension\/?$/;
const scriptsCopy = (ext: InstalledExtension, path: string | null) => (path ? loadedFrom(ext, path) : !!ext.path && SCRIPTS_COPY.test(ext.path));

const BLOCKED = "Ardia Scripts can only hold content scripts, and the engine blocked this copy.";

async function load(profile: string, path: string): Promise<ScriptsOutcome> {
  try {
    const find = async (match: (x: InstalledExtension) => boolean) => (await listExtensions(profile)).find(match);
    const existing = await find((x) => loadedFrom(x, path));
    if (existing && !existing.enabled && !existing.blockedByPolicy) {
      await reloadExtension(existing.id, profile);
      return { disabled: true };
    }
    const id = await installExtension({ path }, profile);
    const loaded = await find((x) => x.id === id);
    if (!loaded) return { error: "The extension didn't load." };
    if (loaded.enabled) return { ok: true };
    if (loaded.blockedByPolicy) return { error: loaded.errors[0] ?? BLOCKED };
    return loaded.state === "DISABLED" ? { disabled: true } : { error: `The extension is ${loaded.state.toLowerCase()}.` };
  } catch (error) {
    return { error: errorText(error) };
  }
}

async function loadedIn(profile: string, path: string): Promise<boolean> {
  try {
    return (await listExtensions(profile)).some((x) => loadedFrom(x, path) && x.enabled);
  } catch {
    return false;
  }
}

async function unload(profile: string, path: string | null): Promise<ScriptsOutcome> {
  try {
    for (const ext of (await listExtensions(profile)).filter((x) => scriptsCopy(x, path))) await uninstallExtension(ext.id, profile);
    noteLoaded(profile, false);
    return { removed: true };
  } catch (error) {
    return { error: errorText(error) };
  }
}

const withError = (unloaded: ScriptsOutcome, refused: string): ScriptsOutcome =>
  "error" in unloaded ? { error: `${refused} (and the loaded copy couldn't be removed: ${unloaded.error})` } : { error: refused };

type Wanted = "present" | "absent";
const wantedBy = (outcome: ScriptsOutcome): Wanted => ("removed" in outcome ? "absent" : "present");
const applied = new Map<string, { generation: number; wanted: Wanted; outcome: ScriptsOutcome }>();
let seeded = false;
let lastStatus: string | null = null;
const STATUS_VERSION = 1;
const STATUS_MIGRATIONS: Migrations = { 0: unchanged };

async function seed() {
  if (seeded) return;
  seeded = true;
  const consent = consentToken();
  try {
    lastStatus = await readUserScriptsStatus();
    const status = parseSaved(lastStatus, STATUS_VERSION, STATUS_MIGRATIONS) as Status | null;
    if (!status || typeof status.generation !== "number" || !status.profiles) return;
    for (const [engine, names] of scriptsTargets(useBrowser.getState())) {
      const outcomes = names.map((n) => status.profiles[n]);
      const outcome = outcomes[0];
      if (!outcome || "error" in outcome || outcomes.some((o) => JSON.stringify(o) !== JSON.stringify(outcome))) continue;
      applied.set(engine, { generation: status.generation, wanted: wantedBy(outcome), outcome });
    }
  } catch (error) {
    warnFor(consent, "[scripts] couldn't read status.json", error);
  }
}

async function reconcile(flight: Flight) {
  if (!enabled()) return;
  const epoch = offEpoch;
  await seed();
  const folder: UserScriptsFolder = await readUserScripts();
  if ("path" in folder && folder.path) knownPath = folder.path;
  if (!enabled() || flight.again) return;
  if (folder.state === "empty" || folder.state === "busy" || folder.state === "pending") return;
  const generation = folder.generation ?? 0;
  const targets = openedTargets(scriptsTargets(useBrowser.getState()));
  const outcomes = new Map<string, ScriptsOutcome>();
  const refused = folder.state === "invalid" ? folder.error : null;
  const loadPath = folder.state === "ready" ? folder.path : null;
  const unloadPath = folder.state === "absent" || folder.state === "invalid" ? folder.path : null;
  const wanted: Wanted = loadPath ? "present" : "absent";
  for (const engine of targets.keys()) {
    const done = applied.get(engine);
    const cached = refused === null && done?.generation === generation && done.wanted === wanted ? done.outcome : null;
    let outcome: ScriptsOutcome;
    if (cached) outcome = cached;
    else if (refused !== null) outcome = unloadPath ? withError(await unload(engine, unloadPath), refused) : { error: refused };
    else if (loadPath) {
      if (!enabled() || epoch !== offEpoch) return;
      outcome = await load(engine, loadPath);
      if (!enabled() || epoch !== offEpoch) {
        await unload(engine, loadPath);
        return;
      }
    } else if (unloadPath) outcome = await unload(engine, unloadPath);
    else outcome = { removed: true };
    noteLoaded(engine, "ok" in outcome && (!cached || (!!loadPath && (await loadedIn(engine, loadPath)))));
    if (!cached && (await readUserScripts()).token !== folder.token) {
      applied.delete(engine);
      flight.repeat();
      return;
    }
    outcomes.set(engine, outcome);
    if (!("error" in outcome)) applied.set(engine, { generation, wanted, outcome });
    if (!enabled()) return;
  }
  if (flight.again || !enabled()) return;
  const status: Status = { generation, profiles: {} };
  for (const [engine, names] of targets) for (const name of names) status.profiles[name] = outcomes.get(engine)!;
  const json = versionedJson(status, STATUS_VERSION, "version", 2);
  if (json === lastStatus) return;
  await writeUserScriptsStatus(json);
  lastStatus = json;
}

async function unloadEverywhere(consent: ConsentToken | null) {
  const folder = await readUserScripts().catch(() => null);
  if (folder && "path" in folder && folder.path) knownPath = folder.path;
  const engines = new Set([...openedTargets(scriptsTargets(useBrowser.getState())).keys(), ...useUserScriptsActive.getState().profiles]);
  for (const engine of engines) {
    if (enabled()) return;
    const outcome = await unload(engine, knownPath);
    if ("error" in outcome) warnFor(consent, `[scripts] couldn't unload the ardia scripts from ${engine}`, outcome.error);
    else if (applied.delete(engine)) noteScriptsUnloaded(consent);
  }
}

const schedule = singleFlight(async (flight) => {
  const consent = consentToken();
  try {
    if (enabled()) await reconcile(flight);
    else await unloadEverywhere(consent);
  } catch (error) {
    warnFor(consent, "[scripts] couldn't apply the ardia scripts", error);
  }
});

let started = false;

export function startUserScripts() {
  if (started) return;
  started = true;
  onUserScriptsChange(schedule);
  let watching: boolean | null = null;
  let key = "";
  const sync = (s: BrowserState) => {
    const on = programControlOn(s);
    const nextKey = targetsKey(openedTargets(scriptsTargets(s)));
    if (on === watching && nextKey === key) return;
    if (on !== (watching ?? false)) {
      if (!on) offEpoch++;
      watchUserScripts(on);
    }
    watching = on;
    key = nextKey;
    void schedule();
  };
  sync(useBrowser.getState());
  useBrowser.subscribeTo(["settings", "profileOrder", "profiles"], (s, prev) => {
    if (s.settings.cliControl !== prev.settings.cliControl || programControlOn(s) !== watching || s.profileOrder !== prev.profileOrder || s.profiles !== prev.profiles) sync(s);
  });
  onProfilesOpened(() => sync(useBrowser.getState()));
}

if (__DEV__) (globalThis as { acUserScripts?: unknown }).acUserScripts = { schedule, applied, scriptsTargets };
