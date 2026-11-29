import type { ControlConsentRead } from "../../../packages/shell/src/automation";
import { hostSupports, invokeHost, type ArdiaHost } from "./host.ts";

export const CONTROL_CONSENT_METHODS = ["ArdiaControlConsent.read", "ArdiaControlConsent.write"] as const;

const UNAVAILABLE: ControlConsentRead = { status: "unavailable", reason: "this host keeps no control consent record" };
const PRIVATE_REFUSAL: ControlConsentRead = { status: "refused", reason: "a private window can't turn on control" };

const unreachable = (error: unknown): ControlConsentRead => ({ status: "unavailable", reason: error instanceof Error ? error.message : String(error) });

export const hostKeepsControlConsent = (host: ArdiaHost) => CONTROL_CONSENT_METHODS.every((method) => hostSupports(method, host));

const raises = (grant: unknown) => !!grant && typeof grant === "object" && Object.values(grant).some((on) => on === true);

export function controlConsentModuleMethod(host: ArdiaHost, name: string, method: string): unknown {
  if (name !== "ArdiaControlConsent") return undefined;
  const kept = hostKeepsControlConsent(host);
  if (method === "read") return kept ? () => invokeHost<ControlConsentRead>("ArdiaControlConsent.read", { args: [] }, host).catch(unreachable) : () => UNAVAILABLE;
  if (method === "write")
    return (grant: unknown) => {
      if (host.bootstrap.privateWindow && raises(grant)) return PRIVATE_REFUSAL;
      return kept ? invokeHost<ControlConsentRead>("ArdiaControlConsent.write", { args: [grant] }, host).catch(unreachable) : UNAVAILABLE;
    };
  return undefined;
}
