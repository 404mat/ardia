import { configureExtension } from "../../platform/extensions";
import { refreshExtensionsAfterChange } from "./lists";
import { consentToken } from "../telemetry/client";
import { warnFor } from "../telemetry/logs";
import { noteExtensionSiteChange } from "../telemetry/usage";
import { extensionSiteLabel, extensionSitePattern, extensionSiteWithSubdomains } from "./sitePatterns";

export { extensionSiteLabel, extensionSitePattern } from "./sitePatterns";

const NOT_ASKED = "This extension doesn't ask for that site";
const COVERS_EVERY_SITE = "That covers every site";
const INVALID_SITE = "Enter a site like example.com or https://*.example.com. A port needs http:// or https:// in front.";
const ADD_FAILED = "Ardia couldn't give the extension access to that site.";
const NOT_ASKED_WITH_SUBDOMAINS = "This extension doesn't ask for that site or any of its subdomains.";

const engineSaid = (error: unknown) => {
  const message = (error as { message?: unknown } | null)?.message;
  return typeof message === "string" ? message.trim().replace(/\.$/, "") : "";
};
const reason = (error: unknown, fallback: string) => {
  const said = engineSaid(error);
  return said ? `${said}.` : fallback;
};

type SiteChange = Parameters<typeof configureExtension>[2];
type SiteFailure = { said: string; problem: string };

async function changeSite(profile: string, id: string, options: SiteChange, done: "added" | "addedWithSubdomains" | "removed", fallback: string): Promise<SiteFailure | null> {
  const consent = consentToken();
  let failure: SiteFailure | null = null;
  try {
    await configureExtension(id, profile, options);
  } catch (error) {
    if (consent) warnFor(consent, "[extensions] site change failed", error);
    failure = { said: engineSaid(error), problem: reason(error, fallback) };
  }
  noteExtensionSiteChange(failure ? "failed" : done, consent);
  await refreshExtensionsAfterChange(profile, consent);
  return failure;
}

export type SiteAddProblem = { message: string; withSubdomains: string | null };

export async function addExtensionSite(profile: string, id: string, typed: string): Promise<SiteAddProblem | null> {
  const site = extensionSitePattern(typed);
  if (!site) return { message: INVALID_SITE, withSubdomains: null };
  const failure = await changeSite(profile, id, { siteAccess: "specificSites", grantSite: site }, "added", ADD_FAILED);
  if (!failure) return null;
  const withSubdomains = failure.said === NOT_ASKED ? extensionSiteWithSubdomains(site) : null;
  if (!withSubdomains) return { message: failure.problem, withSubdomains: null };
  const label = extensionSiteLabel(site);
  return { message: `This extension doesn't ask for ${label} itself. Allow ${label} and all its subdomains? It gets the ones it asks for, now and after it updates.`, withSubdomains };
}

export async function addExtensionSiteWithSubdomains(profile: string, id: string, pattern: string): Promise<SiteAddProblem | null> {
  const failure = await changeSite(profile, id, { siteAccess: "specificSites", grantSite: pattern }, "addedWithSubdomains", ADD_FAILED);
  if (!failure) return null;
  return { message: failure.said === NOT_ASKED || failure.said.startsWith(COVERS_EVERY_SITE) ? NOT_ASKED_WITH_SUBDOMAINS : failure.problem, withSubdomains: null };
}

export const removeExtensionSite = async (profile: string, id: string, site: string) =>
  (await changeSite(profile, id, { revokeSite: site }, "removed", "Ardia couldn't take that site away from the extension."))?.problem ?? null;

export const noteExtensionSitePickerCancelled = () => noteExtensionSiteChange("cancelled");
