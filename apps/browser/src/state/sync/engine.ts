import { asSecret, reveal, type Secret } from "@ardia/core";
import { emptyScope, EXTENSION_PREFIX, syncScope, SyncNative, visible, type FolderInfo, type PhraseResult } from "../../platform/sync";
import { create } from "zustand";
import { useBrowser } from "../browser/store";
import { engineProfile } from "../browser/model";
import { historyExpired } from "./historyAdapter";
import { settleRetiredDefaultsWithoutSync, settleSettingsFromSavedSync } from "./settingsAdapter";
import { appAdapters, extensionsOf, forgetScopeAdapters, profileAdapters, typeSynced, watchSyncedExtensions } from "./scopeAdapters";
import { APP_SCOPE, emptyDoc, emptyUi, typeSyncedFor, type SendTarget, type SyncDoc, type SyncUi } from "./syncDoc";
import { consentedSyncEdits } from "./passwordConsent";
import { syncFiles } from "./syncFiles";
import { settleThemeAdoption, themeChosenHere } from "./syncThemes";
import { editClock, startEditClock } from "./editClock";
import { appScopeOf, linkProfiles, readyToPair, retireDeletedProfile } from "./profileLinks";
import { summarize } from "./syncSummary";
import { markNewSync, sessionMarkHooks, settleLaunchMark } from "./sessionMarks";
import { noteChainHealthy, noteChainMissing, noteCycle, timedCycle } from "./cycleWork";
import { exposeDevSync } from "./devSync";
import { folderScopes, moveChain, noteFolderMove, noteTurnOn, type FolderMoveResult, type TurnOnFolder } from "./folderMove";
import { chainCheckedTransport, folderLossAfter, publishChainGone, recreateChainFolder, reseedPendingScopes, type FolderRecreateResult } from "./folderRecovery";
import { freezeRemovals, settleRemovals } from "./profileRemoval";
import { profileScope } from "./records";
import { queueSend, sendTargetsIn } from "./sentTabs";
import { errorText } from "../../lib/errors";
import { oneAtATime } from "../../lib/oneAtATime";
import { isQuitting, saveBeforeQuit } from "../app/quit";
import { onProfilesOpened, profileOpened } from "../profiles/profileLoading";
import { onProfileDeleted } from "../profiles/profiles";
export { takeSyncDataCounts } from "../telemetry/syncSafetyCounts";
import { openTabsClosed, recordOpenTabCloses } from "./openTabCloses";
import { PLATFORM_TERMS } from "../../lib/platformTerms";
import { consentToken, type ConsentToken } from "../telemetry/client";
import { warnFor } from "../telemetry/logs";

export { onTabsReceived } from "./sentTabs";
export { takeSnapshotWrites } from "./cycleWork";

const CYCLE_MS = 15_000;
const AFTER_EDIT_MS = 3_000;

export const useSync = create<SyncUi>()(() => emptyUi(SyncNative ? "off" : "unavailable"));
export const whenSyncCore = <Consent>(consent: Consent, emit: (core: "rust" | "native", consent: Consent) => void) => emit(SyncNative?.core === "rust" ? "rust" : "native", consent);

export const currentSyncFolder = () => useSync.getState().folder;

let doc: SyncDoc = emptyDoc();
let cycle: Promise<void> | null = null;
let again = false;
let forcePasswordsNext = false;
let timer: ReturnType<typeof setTimeout> | undefined;
let stateLoading: Promise<unknown> = Promise.resolve();
const { read, loadState, persistJournal, persistApplying, watchScope, save, saveDocNow, startOver, settleOwedReset, checkpoint } = syncFiles(() => doc, sessionMarkHooks(() => doc));

const load = () => { const loaded = read(); if (loaded) doc = loaded; };

function publishUi(patch: Partial<SyncUi> = {}) {
  if (doc === settingUp) return;
  if (!doc.enabled || !typeSyncedFor(doc.types, "settings", true)) settleRetiredDefaultsWithoutSync();
  useSync.setState({
    enabled: doc.enabled,
    joining: doc.enabled && doc.joining,
    reseeding: doc.enabled && (!!doc.reseedScopes?.length || !!doc.reseedCycleOwed),
    dataMissing: doc.enabled && useSync.getState().dataMissing,
    folder: doc.folder,
    types: { ...doc.types },
    profiles: { ...doc.profiles },
    lastSyncedAt: doc.lastSyncedAt,
    ...(doc.enabled ? summarize(doc) : { devices: [], remoteTabs: {}, remoteProfiles: [], pending: 0, firstSync: false }),
    ...patch,
  });
}

const watchExtensions = () => watchSyncedExtensions(doc);

const scheduleSync = (delay = AFTER_EDIT_MS) => void (doc.enabled && (clearTimeout(timer), (timer = setTimeout(() => void runCycle(), delay))));

let stopping = false, settingUp: SyncDoc | null = null;
let folderOp: Promise<unknown> | null = null;
const folderOpSettled = async () => { while (folderOp) await folderOp.catch(() => {}); };

export const syncWritesOpen = () => doc.enabled && !stopping && !["starting", "locked", "off", "unavailable"].includes(useSync.getState().status);

export async function syncNow(stillWanted: () => void = () => {}): Promise<boolean> {
  while (folderOp || cycle) await (folderOp ?? cycle)!.catch(() => {});
  if (stopping || !doc.enabled || useSync.getState().status === "locked") return false;
  stillWanted();
  await runCycle({ forcePasswords: true });
  return true;
}

type CycleOptions = { retiring?: boolean; forcePasswords?: boolean };

async function runCycle({ retiring = false, forcePasswords = false }: CycleOptions = {}) {
  if (!SyncNative || !doc.enabled || doc === settingUp || folderOp || !doc.folder || !doc.deviceId || useSync.getState().status === "locked") return;
  if (cycle) {
    again = true;
    forcePasswordsNext ||= forcePasswords;
    return;
  }
  const options = { retiring, forcePasswords: forcePasswords || forcePasswordsNext };
  forcePasswordsNext = false;
  cycle = timedCycle(Date.now(), cycleOnce(SyncNative, doc.folder, doc.deviceId, options));
  try {
    await cycle;
  } finally {
    cycle = null;
  }
}

const clockFor = (device: string) => (editClock().device !== device && startEditClock(device, doc.clock), editClock());

async function cycleOnce(native: NonNullable<typeof SyncNative>, folder: string, device: string, { retiring, forcePasswords }: Required<CycleOptions>) {
  const consent = consentToken();
  const gone = (status: string) => publishChainGone(status, { native, doc, folder, consent, wasOffline: useSync.getState().status === "offline", publish: publishUi });
  await stateLoading;
  if (useSync.getState().status === "locked") return;
  clearTimeout(timer);
  const slow = setTimeout(() => useSync.getState().status === "updated" && publishUi({ status: "updating" }), 1000);
  try {
    watchExtensions();
    if (await gone(await native.chainStatus(folder))) return;
    const { transport, confirmChain } = chainCheckedTransport(native, folder), clock = clockFor(device);
    if (doc.reseedScopes?.length) await reseedPendingScopes({ native, doc, folder, device, clock, watchScope, persistJournal, save });
    const app = appScopeOf(doc, consent);
    if (freezeRemovals(doc)) save();
    const appSettled = watchScope(APP_SCOPE, app, clock);
    try {
      const options = { persist: persistJournal(APP_SCOPE), persistApplying: persistApplying(APP_SCOPE), holdApply: isQuitting };
      noteCycle(consent, await syncScope({ scope: APP_SCOPE, state: app, transport, adapters: appAdapters(doc, retiring), clock, device, options }));
    } finally {
      await appSettled();
    }
    settleRemovals(doc, app);
    if (app.joined && readyToPair(doc, app) && !isQuitting()) linkProfiles(doc, app);
    settleThemeAdoption(doc.profiles, app, true);
    let pending = app.pending;
    const s = useBrowser.getState();
    for (const [profileId, link] of Object.entries(doc.profiles)) {
      const exists = !!s.profiles[profileId];
      const retire = retiring || !!link.retire;
      if (!retire && (!exists || !link.enabled)) continue;
      const scope = profileScope(link.syncId);
      const state = (doc.scopes[scope] ??= emptyScope());
      const settled = watchScope(scope, state, clock);
      try {
        const options = { expired: historyExpired, persist: persistJournal(scope), persistApplying: persistApplying(scope), holdApply: isQuitting };
        noteCycle(consent, await syncScope({ scope, state, transport, adapters: profileAdapters(doc, profileId, retire, forcePasswords, consent), clock, device, options }));
      } finally {
        await settled();
      }
      pending += state.pending;
      if (!retire && !isQuitting() && typeSynced(doc, "extensions", profileId) && profileOpened(engineProfile(useBrowser.getState(), profileId))) await extensionsOf(profileId).reconcile(visible(state, EXTENSION_PREFIX), Date.now(), isQuitting);
      if (retire) {
        delete link.retire;
        if (!exists) {
          delete doc.scopes[scope];
          delete doc.sends?.[scope];
          delete doc.profiles[profileId];
        }
      }
    }
    doc.clock = clock.last;
    await confirmChain();
    delete doc.reseedScopes;
    delete doc.reseedCycleOwed;
    doc.lastSyncedAt = Date.now();
    noteChainHealthy(doc, folder);
    publishUi({ status: "updated", error: null, pending, dataMissing: false, passwordsNeedConsent: await passwordConsentMissing(native) });
  } catch (error) {
    const code = (error as { code?: unknown } | null)?.code;
    const lost = await folderLossAfter(native, folder, error, !doc.chainOutage);
    if (lost === "back") {
      noteChainMissing(doc, folder, consent, false);
      again = true;
    } else if (lost) await gone(lost);
    else if (code === "ERR_SYNC_FOLDER_UNREADABLE") {
      publishUi({ status: "offline", error: "The sync folder can’t be read. Check that it’s still there and that Ardia can open it." });
    } else if (useSync.getState().status !== "locked") {
      warnFor(consent, "[sync] cycle failed", error);
      publishUi({ status: "stalled", error: errorText(error) });
    }
  } finally {
    clearTimeout(slow);
    save();
    if (doc.enabled) {
      scheduleSync(again ? 0 : CYCLE_MS);
      again = false;
    }
  }
}

export const adoptProfileTheme = (profileId: string): void => void (themeChosenHere(doc, profileId) && (save(), doc.enabled && scheduleSync(AFTER_EDIT_MS)));

export const retireProfile = (profileId: string): void => void (doc.enabled && retireDeletedProfile(doc, profileId) && (cycle || save(), scheduleSync()));

async function loadSavedState(consent: ConsentToken | null = null) {
  const loading = doc;
  const installed = await loadState(loading);
  if (installed && doc === loading && doc.enabled) (settleLaunchMark(doc, consent), save());
  startEditClock(doc.deviceId ?? "", doc.clock);
  settleSettingsFromSavedSync(doc.scopes[APP_SCOPE], installed && doc === loading && doc.enabled && !stopping && typeSyncedFor(doc.types, "settings", true));
  settleThemeAdoption(doc.profiles, doc.scopes[APP_SCOPE], false);
}

export const folderInfo = async (path?: string | null): Promise<FolderInfo | null> => (await SyncNative?.folderInfo(path ?? doc.folder ?? null)) ?? null;

const pointAt = (path: string) => void ((doc.folder = path), save(), publishUi());

export const setSyncFolder = (path: string) => void (doc.enabled || pointAt(path));

export async function chooseSyncFolder(): Promise<string | null> {
  const picked = (await SyncNative?.chooseFolder(doc.folder)) ?? null;
  if (picked) setSyncFolder(picked);
  return picked;
}

function runFolderOp<R>(
  work: (native: NonNullable<typeof SyncNative>, folder: string) => Promise<R>,
  after: (result: R | { error: "busy" | "locked" }) => void | Promise<void>,
  allowStarting = true,
): Promise<R | { error: "busy" | "locked" }> {
  const native = SyncNative, status = useSync.getState().status;
  if (!native || !doc.enabled || !doc.folder || stopping || folderOp || (!allowStarting && status === "starting")) return Promise.resolve({ error: "busy" });
  if (status === "locked") return Promise.resolve({ error: "locked" });
  clearTimeout(timer);
  const run = (async (): Promise<R | { error: "busy" | "locked" }> => {
    while (cycle) await cycle.catch(() => {});
    if (stopping || !doc.enabled || !doc.folder) return { error: "busy" };
    if (useSync.getState().status === "locked") return { error: "locked" };
    return work(native, doc.folder);
  })().finally(() => (folderOp = null));
  folderOp = run;
  return run.then(async (result) => ((await after(result)), result));
}

export const moveSyncFolder = (to: string): Promise<FolderMoveResult> =>
  runFolderOp<FolderMoveResult>(
    async (native, from) => {
      const result = await moveChain(native, from, to, folderScopes(doc)).catch((error: unknown): FolderMoveResult => ({ error: "failed", message: errorText(error) }));
      if ("ok" in result && result.ok !== "same") pointAt(to);
      return noteFolderMove(result);
    },
    () => scheduleSync(0),
  );

export const recreateSyncFolder = (): Promise<FolderRecreateResult> => {
  const consent = consentToken();
  return runFolderOp<FolderRecreateResult>(
    (native, folder) =>
      doc.deviceId
        ? recreateChainFolder({ native, doc, folder, device: doc.deviceId, clock: clockFor(doc.deviceId), watchScope, persistJournal, save, saveNow: saveDocNow, consent, onUpdating: () => publishUi({ status: "updating", error: null }), publish: publishUi })
        : Promise.resolve({ error: "busy" }),
    async (result) => {
      if ("ok" in result && doc.enabled && !stopping && useSync.getState().status !== "locked") await runCycle({ forcePasswords: true });
      else if (doc.enabled && !stopping) scheduleSync("error" in result && result.error === "exists" ? 0 : CYCLE_MS);
    },
    false,
  );
};

async function begin(native: NonNullable<typeof SyncNative>, folder: string, deviceId: string, joining: boolean, consent: ConsentToken | null): Promise<string | null> {
  const before = doc;
  const begun: SyncDoc = (doc = { ...emptyDoc(), types: doc.types, enabled: true, folder, deviceId, setupAt: Date.now(), joining, deviceCheckpoints: true });
  markNewSync((settingUp = begun));
  const failed = await startOver(consent).then(() => null, (error: unknown) => (warnFor(consent, "[sync] couldn't save sync.json to start syncing", error), { error }));
  if (settingUp === begun) settingUp = null;
  if (doc !== begun) return failed ? notSavedText(failed.error) : null;
  if (!failed) return (publishUi({ status: "starting", error: null }), scheduleSync(0), null);
  doc = before;
  const forgetKey = async () => void (await native.forget(deviceId).catch((error: unknown) => warnFor(consent, "[sync] couldn't forget a sync key that never saved", error)));
  void startOver(consent, forgetKey).catch((again: unknown) => warnFor(consent, "[sync] couldn't save sync.json after a start that failed", again));
  publishUi({ status: "off", error: null });
  return notSavedText(failed.error);
}

const notSavedText = (error: unknown) => `Sync couldn’t save its settings on this ${PLATFORM_TERMS.computer}: ${errorText(error)}`;

const priorStopSaved = (consent: ConsentToken | null): Promise<string | null> => settleOwedReset(consent).then(() => null, (error: unknown) => (warnFor(consent, "[sync] couldn't finish stopping sync before starting again", error), notSavedText(error)));
const oneSetupChangeAtATime = oneAtATime();

export const turnOnSync = (folder: string, how?: TurnOnFolder): Promise<{ ok: true } | { error: string }> => oneSetupChangeAtATime(() => turnOn(folder, how));

async function turnOn(folder: string, how?: TurnOnFolder): Promise<{ ok: true } | { error: string }> {
  const native = SyncNative, consent = consentToken();
  if (!native) return { error: "Sync isn’t available in this build." };
  await folderOpSettled();
  const unsaved = await priorStopSaved(consent);
  if (unsaved) return { error: unsaved };
  const deviceId = native.newDeviceId();
  try {
    if (!(await native.createPhrase(deviceId))) return { error: `Couldn’t save the sync key in ${PLATFORM_TERMS.secretStore}.` };
    await native.createChain(folder);
  } catch (error) {
    await native.forget(deviceId);
    return { error: `Couldn’t use that folder: ${errorText(error)}` };
  }
  const notSaved = await begin(native, folder, deviceId, false, consent);
  if (notSaved) return { error: notSaved };
  noteTurnOn(how);
  return { ok: true };
}

export async function enterRecoveryPhrase(folder: string, phrase: Secret<"syncPhrase">): Promise<PhraseResult | { error: "unavailable" } | { error: "notSaved"; message: string }> {
  const native = SyncNative, consent = consentToken();
  if (!native) return { error: "unavailable" };
  await folderOpSettled();
  if (doc.enabled && doc.deviceId && useSync.getState().status === "locked") {
    const result = await native.enterPhrase(doc.deviceId, reveal(phrase), doc.folder ?? folder);
    if ("ok" in result) {
      await loadSavedState();
      publishUi({ status: "starting", error: null });
      scheduleSync(0);
    }
    return result;
  }
  return oneSetupChangeAtATime(async () => {
    const unsaved = await priorStopSaved(consent);
    if (unsaved) return { error: "notSaved", message: unsaved };
    const deviceId = native.newDeviceId();
    const result = await native.enterPhrase(deviceId, reveal(phrase), folder);
    if (!("ok" in result)) return result;
    const notSaved = await begin(native, folder, deviceId, true, consent);
    return notSaved ? { error: "notSaved", message: notSaved } : result;
  });
}

export async function stopSync({ deleteData = false } = {}) {
  const native = SyncNative, consent = consentToken(), shown = doc.folder;
  await folderOpSettled();
  if (!native || !doc.enabled || stopping) return;
  stopping = true;
  await oneSetupChangeAtATime(() => retire(native, deleteData ? [...new Set([doc.folder, shown])] : [], consent).finally(() => (stopping = false)));
}

async function retire(native: NonNullable<typeof SyncNative>, deleteIn: (string | null)[], consent: ConsentToken | null) {
  clearTimeout(timer);
  const reportFailure = (error: unknown) => warnFor(consent, "[sync] the last cycle before stopping failed", error);
  while (cycle) await cycle.catch(reportFailure);
  if (useSync.getState().status !== "locked") await runCycle({ retiring: true }).catch(reportFailure);
  clearTimeout(timer);
  const folder = doc.folder;
  for (const target of deleteIn) if (target) await native.deleteChain(target).catch((error: unknown) => warnFor(consent, "[sync] deleting sync data failed", error));
  const device = doc.deviceId;
  doc = { ...emptyDoc(), folder, types: doc.types };
  forgetScopeAdapters();
  const forgetKey = async () => void (device && (await native.forget(device).catch((error: unknown) => warnFor(consent, "[sync] couldn't forget the stopped sync key", error))));
  await startOver(consent, forgetKey).catch((error: unknown) => warnFor(consent, "[sync] couldn't save sync.json to stop syncing; its settings and key stay until it saves", error));
  publishUi({ status: "off", error: null });
}

const docChanged = () => void (save(), publishUi(), scheduleSync(0));

export const { setTypeSynced, setProfileSynced, setOpenTabsSynced, addRemoteProfile, removeRemoteProfile, removeSyncedDevice, passwordConsentMissing } = consentedSyncEdits(() => doc, docChanged, publishUi, () => void (forcePasswordsNext = true));

export const sendTargets = (profileId: string): SendTarget[] => (useSync.getState().status === "locked" ? [] : sendTargetsIn(doc, profileId));

export function sendTab(tabId: string, deviceId: string): boolean {
  if (useSync.getState().status === "locked" || !queueSend(doc, tabId, deviceId)) return false;
  save();
  scheduleSync(0);
  return true;
}

export const appScopeRecords = () => doc.scopes[APP_SCOPE]?.records ?? {};

export function startSync() {
  if (!SyncNative) return;
  load();
  publishUi({ status: doc.enabled ? "starting" : "off" });
  watchExtensions();
  if (doc.enabled && doc.deviceId) {
    const consent = consentToken();
    stateLoading = SyncNative.unlock(doc.deviceId)
      .then(async (ok) => {
        if (!ok) return publishUi({ status: "locked", error: `Enter your recovery phrase to keep syncing on this ${PLATFORM_TERMS.computer}.` });
        await loadSavedState(consent);
        publishUi();
        scheduleSync(500);
      })
      .catch((error: unknown) => {
        warnFor(consent, "[sync] unlocking at launch failed", error);
        publishUi({ status: "stalled", error: errorText(error) });
      });
  }
  saveBeforeQuit(checkpoint);
  onProfileDeleted(retireProfile);
  onProfilesOpened(() => {
    if (!doc.enabled || !doc.deviceId) return;
    watchExtensions();
    scheduleSync();
  });
  useBrowser.subscribeTo(["tabs", "bookmarks", "settings", "profiles", "profileOrder", "groups"], (s, prev) => {
    if (!doc.enabled) return;
    const closed = !isQuitting() && recordOpenTabCloses(doc, openTabsClosed(s, prev));
    if (closed && !cycle) save();
    if (closed || (!cycle && (s.bookmarks !== prev.bookmarks || s.settings !== prev.settings || s.profiles !== prev.profiles || s.profileOrder !== prev.profileOrder || s.groups !== prev.groups))) scheduleSync();
  });
  if (__DEV__)
    exposeDevSync({ useSync, syncNow, turnOnSync, enterRecoveryPhrase: (folder: string, text: string) => enterRecoveryPhrase(folder, asSecret("syncPhrase", text)), stopSync, setTypeSynced, setProfileSynced, setOpenTabsSynced, addRemoteProfile, removeRemoteProfile, removeSyncedDevice, setSyncFolder, moveSyncFolder, recreateSyncFolder, folderInfo, doc: () => doc, native: SyncNative });
}
