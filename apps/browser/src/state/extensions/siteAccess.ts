import { configureExtension } from "../../platform/extensions";
import { refreshExtensionsAfterChange } from "./lists";
import { consentToken } from "../telemetry/client";
import { warnFor } from "../telemetry/logs";
import { noteExtensionSiteChange } from "../telemetry/usage";
import { extensionSitePattern, extensionSiteWithSubdomains } from "./sitePatterns";

export { extensionSiteLabel, extensionSitePattern } from "./sitePatterns";

const NOT_ASKED = "This extension doesn't ask for that site.";
const INVALID_SITE = "Enter a site like example.com or https://*.example.com. A port needs http:// or https:// in front.";

const reason = (error: unknown, fallback: string) => {
  const message = (error as { message?: unknown } | null)?.message;
  return typeof message === "string" && message.trim() ? `${message.trim().replace(/\.$/, "")}.` : fallback;
};

type SiteChange = Parameters<typeof configureExtension>[2];

async function changeSite(profile: string, id: string, changes: SiteChange[], fallback: string): Promise<string | null> {
  const consent = consentToken();
  let problem: string | null = null;
  let failure: unknown = null;
  let tried = 0;
  for (const options of changes) {
    tried++;
    try {
      await configureExtension(id, profile, options);
      problem = null;
      break;
    } catch (error) {
      failure = error;
      problem = reason(error, fallback);
      if (problem !== NOT_ASKED) break;
    }
  }
  if (problem && consent) warnFor(consent, "[extensions] site change failed", failure);
  noteExtensionSiteChange(problem ? "failed" : changes[0]?.revokeSite ? "removed" : tried > 1 ? "addedWithSubdomains" : "added", consent);
  await refreshExtensionsAfterChange(profile, consent);
  return problem;
}

export function addExtensionSite(profile: string, id: string, typed: string): Promise<string | null> {
  const site = extensionSitePattern(typed);
  if (!site) return Promise.resolve(INVALID_SITE);
  const withSubdomains = extensionSiteWithSubdomains(site);
  const grants = withSubdomains ? [site, withSubdomains] : [site];
  return changeSite(profile, id, grants.map((grantSite) => ({ siteAccess: "specificSites", grantSite })), "Ardia couldn't give the extension access to that site.");
}

export const removeExtensionSite = (profile: string, id: string, site: string) =>
  changeSite(profile, id, [{ revokeSite: site }], "Ardia couldn't take that site away from the extension.");

export const noteExtensionSitePickerCancelled = () => noteExtensionSiteChange("cancelled");
