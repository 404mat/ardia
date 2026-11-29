import { CONTROL_CONSENT_KEYS, nativeModule, type ControlConsentGrant, type ControlConsentKey, type ControlConsentRead } from "@ardia/shell";
import { errorText } from "../lib/errors";

export { CONTROL_CONSENT_KEYS };
export type { ControlConsentGrant, ControlConsentKey, ControlConsentRead };

const unavailable = (error: unknown): ControlConsentRead => ({ status: "unavailable", reason: errorText(error) });

function attempt(call: () => ControlConsentRead | Promise<ControlConsentRead>): ControlConsentRead | Promise<ControlConsentRead> {
  try {
    const answer = call();
    return answer instanceof Promise ? answer.catch(unavailable) : answer;
  } catch (error) {
    return unavailable(error);
  }
}

export const readControlConsent = () => attempt(() => nativeModule("ArdiaControlConsent").read());

export const writeControlConsent = (grant: ControlConsentGrant) => attempt(() => nativeModule("ArdiaControlConsent").write(grant));
