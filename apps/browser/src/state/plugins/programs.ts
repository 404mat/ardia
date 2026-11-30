import { linkPluginPrograms, setAfterUpdateQuitConsent, sweepPluginPrograms, takeAfterUpdateQuitStops, unlinkPluginPrograms, type PluginProgramsResult } from "../../platform/plugins";
import { errorText } from "../../lib/errors";
import { notePlugin, notePluginTimes, programLinkCause } from "../telemetry/pluginCounts";
import { consentToken, type ConsentToken } from "../telemetry/consentPeriod";
import { onConsentPeriodChange } from "../telemetry/choice";
import { warnFor } from "../telemetry/consoleConsent";
import { controlStoppedItself, restoreControlAtLaunch } from "../app/programControlSetting";
import { programsBlocked, refreshLegacyInstalls, REGISTRY_UNREADABLE } from "./programRegistry";
import { activeManifest, approvedProgramFiles, currentPlugins, needsProgramFiles, recordOf, UNSAVED, usePlugins, type ProgramsState } from "./store";
import { pluginRecordsSaved } from "./savedState";

const requested = new Map<string, string[]>();
let requests = 0;
let launchWatched = false;
let sweep: "waiting" | "running" | "done" = "waiting";
let sweepTries = 0;
let controlRetried = false;

function setPrograms(name: string, state: ProgramsState | null) {
  usePlugins.setState((s) => {
    const programs = { ...s.programs };
    if (state) programs[name] = state;
    else delete programs[name];
    return { programs };
  });
}

function programNames(name: string): string[] {
  return requested.get(name) ?? currentPlugins().listings[name]?.manifest?.programs.map((p) => p.name) ?? [];
}

function stillLinking(name: string, request: number): boolean {
  const now = currentPlugins().programs[name];
  return now?.state === "linking" && now.request === request;
}

async function link(name: string, consent?: ConsentToken | null) {
  const s = currentPlugins();
  const listing = s.listings[name]!;
  const manifest = activeManifest(s, name)!;
  const hash = listing.hash!;
  const builtIn = !!listing.official && !listing.legacy;
  const request = ++requests;
  requested.set(name, manifest.programs.map((p) => p.name));
  setPrograms(name, { state: "linking", hash, request });
  const programs = manifest.programs.map((p) => (builtIn && p.afterUpdate.length ? { name: p.name, path: p.path, afterUpdate: p.afterUpdate } : { name: p.name, path: p.path }));
  if (programsBlocked()) {
    notePlugin("program_link_failures", consent);
    setPrograms(name, { state: "failed", hash, reason: REGISTRY_UNREADABLE });
    return;
  }
  const files = needsProgramFiles(listing) ? approvedProgramFiles(listing, recordOf(s, name)) : null;
  if (needsProgramFiles(listing) && !files) {
    notePlugin("program_link_failures", consent);
    notePlugin("program_link_needs_approval", consent);
    setPrograms(name, { state: "failed", hash, reason: NEEDS_APPROVAL, review: true });
    const off = await unlinkPluginPrograms(name, manifest.programs.map((p) => p.name), false).then(
      (r) => r.ok || !!r.stale,
      (error: unknown) => (warnFor(consent ?? null, `[plugins] couldn't take ${name}'s programs off PATH`, error), false),
    );
    if (off) withdrawalRetries.delete(name);
    else retryWithdrawal(name, hash, consent ?? null);
    return;
  }
  if (files) {
    const saved = await pluginRecordsSaved(consent ?? null);
    if (!stillLinking(name, request)) return;
    if (!saved) return setPrograms(name, { state: "failed", hash, reason: UNSAVED });
  }
  const result = await linkPluginPrograms({ name, folderId: listing.folderId, approved: hash, version: manifest.version, programs, ...(files ? { payload: files } : {}) }).catch(
    (error: unknown): PluginProgramsResult => ({ ok: false, reason: errorText(error) }),
  );
  if (!stillLinking(name, request) || (!result.ok && result.stale)) return;
  if (!result.ok) {
    notePlugin("program_link_failures", consent);
    notePlugin(result.needsApproval ? "program_link_needs_approval" : programLinkCause(null), consent);
    setPrograms(name, { state: "failed", hash, reason: result.reason ?? "its commands couldn't go on PATH", ...(result.needsApproval ? { review: true as const } : {}) });
    return;
  }
  notePlugin(Object.keys(result.refused).length ? "program_link_failures" : "program_links", consent);
  for (const program of Object.keys(result.refused)) notePlugin(programLinkCause(result.causes?.[program]), consent);
  if (result.kept && Object.keys(result.refused).length) notePlugin("program_links_kept", consent);
  const adoption = adoptionOf(result);
  if (adoption === "adopted") notePlugin("program_adoptions", consent);
  const pending = adoption === "busy" ? retryAdoption(name, consent ?? null) : adoption === "failed" ? "failed" : undefined;
  if (adoption !== "busy") adoptionRetries.delete(name);
  setPrograms(name, { state: "linked", hash, linked: result.linked, refused: result.refused, binDir: result.binDir, ...(pending ? { adoption: pending } : {}) });
}

function withdraw(name: string, remove: boolean, consent?: ConsentToken | null): Promise<unknown> {
  const programs = programNames(name);
  requested.delete(name);
  if (currentPlugins().programs[name]) notePlugin("program_unlinks", consent);
  setPrograms(name, null);
  return unlinkPluginPrograms(name, programs, remove).then(
    (r) => {
      if (!r.ok && !r.stale) warnFor(consent ?? null, `[plugins] couldn't take ${name}'s programs off PATH: ${r.reason ?? "native didn't say why"}`);
      return r;
    },
    (error: unknown) => warnFor(consent ?? null, `[plugins] couldn't take ${name}'s programs off PATH`, error),
  );
}

export const NEEDS_APPROVAL = "Ardia now checks the files a plugin puts on PATH. Review it to put its commands back.";
export const STILL_ON_PATH = "Ardia now checks the files a plugin puts on PATH, and couldn't take its commands off yet. Review it, or Ardia tries again shortly.";

export const CLEANUP_RETRY = { delayMs: 5000, tries: 5 };

const withdrawalRetries = new Map<string, number>();

function retryWithdrawal(name: string, hash: string, consent: ConsentToken | null) {
  const tries = (withdrawalRetries.get(name) ?? 0) + 1;
  withdrawalRetries.set(name, tries);
  const now = currentPlugins().programs[name];
  if (now?.state === "failed" && now.review) setPrograms(name, { ...now, reason: STILL_ON_PATH });
  if (tries >= CLEANUP_RETRY.tries) return;
  setTimeout(() => {
    const still = currentPlugins().programs[name];
    if (still?.state !== "failed" || !still.review || still.hash !== hash) return;
    setPrograms(name, null);
    reconcilePrograms(consent);
  }, CLEANUP_RETRY.delayMs);
}

export function showReviewProblem(name: string, reason: string) {
  const now = currentPlugins().programs[name];
  if (now?.state !== "failed" || !now.review) return;
  setPrograms(name, { ...now, reason });
}

export const programsKeptAtLaunch = (s: Pick<ReturnType<typeof currentPlugins>, "order" | "listings" | "records">): string[] =>
  s.order
    .filter((name) => {
      if (!activeManifest(s, name)?.programs.length) return false;
      const listing = s.listings[name];
      return !needsProgramFiles(listing) || !!approvedProgramFiles(listing, recordOf(s, name));
    })
    .sort();

function sweepAtLaunch(consent: ConsentToken | null) {
  const s = currentPlugins();
  if (!s.loaded) return;
  if (!launchWatched) {
    launchWatched = true;
    void countAfterUpdateQuitStops(consent);
    tellQuitStopsConsent();
    onConsentPeriodChange(tellQuitStopsConsent);
  }
  if (sweep !== "waiting") return;
  sweep = "running";
  let swept: Promise<{ ok: boolean; reason?: string }>;
  try {
    swept = sweepPluginPrograms(programsKeptAtLaunch(s));
  } catch (error) {
    swept = Promise.reject(error);
  }
  void swept
    .then(
      (r) => (r?.ok ? null : (r?.reason ?? "native didn't say why")),
      (error: unknown) => errorText(error),
    )
    .then((problem) => {
      if (problem === null) return void (sweep = "done");
      sweepTries += 1;
      warnFor(consent, `[plugins] couldn't take withdrawn programs off PATH (try ${sweepTries} of ${CLEANUP_RETRY.tries}): ${problem}`);
      if (sweepTries >= CLEANUP_RETRY.tries) return void (sweep = "done");
      sweep = "waiting";
      setTimeout(() => reconcilePrograms(consent), CLEANUP_RETRY.delayMs);
    });
}

function tellQuitStopsConsent() {
  try {
    setAfterUpdateQuitConsent(consentToken() ?? "");
  } catch {}
}

async function countAfterUpdateQuitStops(consent: ConsentToken | null) {
  const stops = await Promise.resolve()
    .then(takeAfterUpdateQuitStops)
    .catch(() => null);
  if (!stops || !consent || stops.consent !== consent) return;
  notePluginTimes("program_after_update_quit_exits", stops.exitedOnTerm, consent);
  notePluginTimes("program_after_update_quit_kills", stops.killed, consent);
}

function retryControlAtLaunch(consent: ConsentToken | null) {
  if (controlRetried || !controlStoppedItself()) return;
  const s = currentPlugins();
  if (!s.loaded || !s.order.some((name) => activeManifest(s, name)?.permissions.control)) return;
  controlRetried = true;
  restoreControlAtLaunch(consent);
}

export function reconcilePrograms(consent?: ConsentToken | null) {
  sweepAtLaunch(consent ?? null);
  retryControlAtLaunch(consent ?? null);
  const s = currentPlugins();
  for (const name of s.order) {
    const manifest = activeManifest(s, name);
    if (!manifest?.programs.length) continue;
    const now = s.programs[name];
    if (now && now.hash === s.listings[name]!.hash) continue;
    void link(name, consent);
  }
  for (const name of Object.keys(s.programs)) if (!activeManifest(s, name)?.programs.length) void withdraw(name, false, consent);
}

export const needsProgramReview = (state: ProgramsState | undefined): boolean => state?.state === "failed" && !!state.review;

export const canRelink = (state: ProgramsState | undefined) =>
  state?.state === "failed" || (state?.state === "linked" && (Object.keys(state.refused).length > 0 || state.adoption === "busy" || state.adoption === "failed"));

export const forgetProgramLink = (name: string) => setPrograms(name, null);

export function relinkPrograms(name: string) {
  if (!canRelink(currentPlugins().programs[name]) || needsProgramReview(currentPlugins().programs[name])) return;
  setPrograms(name, null);
  reconcilePrograms(consentToken());
}

let adoptionChecked = false;

export const ADOPTION_RETRY = { delayMs: 5000, tries: 6 };

type AdoptionOutcome = "adopted" | "already" | "failed" | "busy" | "none";

function adoptionOf(result: { adopted?: boolean; adoptBusy?: boolean; adoption?: string }): AdoptionOutcome {
  if (result.adoption === "adopted" || result.adoption === "already" || result.adoption === "failed" || result.adoption === "busy" || result.adoption === "none") return result.adoption;
  return result.adoptBusy ? "busy" : result.adopted ? "adopted" : "none";
}

const adoptionRetries = new Map<string, number>();

function retryAdoption(name: string, consent: ConsentToken | null): "retrying" | "busy" {
  const tries = adoptionRetries.get(name) ?? 0;
  if (tries >= ADOPTION_RETRY.tries) {
    adoptionRetries.delete(name);
    return "busy";
  }
  adoptionRetries.set(name, tries + 1);
  setTimeout(() => {
    const now = currentPlugins().programs[name];
    if (now?.state !== "linked" || now.adoption !== "retrying") return;
    setPrograms(name, null);
    reconcilePrograms(consent);
  }, ADOPTION_RETRY.delayMs);
  return "retrying";
}

export async function adoptLegacyInstalls(consent: ConsentToken | null): Promise<boolean> {
  const s = currentPlugins();
  if (adoptionChecked || !s.order.length) return false;
  adoptionChecked = true;
  const found = await refreshLegacyInstalls();
  for (const name of Array.isArray(found) ? found : []) {
    if (!activeManifest(currentPlugins(), name)) notePlugin("plugin_adoptions_waiting", consent);
  }
  return false;
}

type OwnProgramsStatus = { state: "none" | "linking" | "linked" | "failed"; linked: string[]; failed: { name: string; reason: string }[]; binDir: string | null };

export function programsStatus(name: string): OwnProgramsStatus {
  const s = currentPlugins();
  const names = activeManifest(s, name)?.programs.map((p) => p.name) ?? [];
  if (!names.length) return { state: "none", linked: [], failed: [], binDir: null };
  const now = s.programs[name];
  if (!now || now.state === "linking" || now.hash !== s.listings[name]?.hash) return { state: "linking", linked: [], failed: [], binDir: null };
  if (now.state === "failed") return { state: "failed", linked: [], failed: names.map((program) => ({ name: program, reason: now.reason })), binDir: null };
  const failed = Object.entries(now.refused).map(([program, reason]) => ({ name: program, reason }));
  return { state: failed.length ? "failed" : "linked", linked: [...now.linked], failed, binDir: now.binDir };
}

export function relinkOwnPrograms(name: string): { ok: true } | { ok: false; reason: string } {
  const s = currentPlugins();
  if (!activeManifest(s, name)?.programs.length) return { ok: false, reason: "This plugin has no programs." };
  if (s.programs[name]?.state === "linking") return { ok: false, reason: "Its programs are being put on PATH now." };
  if (needsProgramReview(s.programs[name])) return { ok: false, reason: NEEDS_APPROVAL };
  setPrograms(name, null);
  reconcilePrograms(consentToken());
  return { ok: true };
}

export const removePrograms = (name: string, consent?: ConsentToken | null) => withdraw(name, true, consent);
