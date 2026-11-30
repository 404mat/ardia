import { SyncNative } from "../../platform/sync";
import { useBrowser } from "../browser/store";
import { engineProfile } from "../browser/model";
import { consentToken } from "../telemetry/client";
import { warnFor } from "../telemetry/logs";
import { profileScope } from "./records";
import { typeSynced } from "./scopeAdapters";
import type { DataType, SyncDoc, SyncUi } from "./syncDoc";
import { syncDocEdits } from "./syncDocEdits";

type Native = NonNullable<typeof SyncNative>;
type PasswordBinding = { profile: string; scope: string };

const answered = <T>(ask: () => Promise<T>) => Promise.resolve().then(ask);

export function consentedSyncEdits(current: () => SyncDoc, changed: () => void, publish: (patch: Partial<SyncUi>) => void, forcePasswords: () => void) {
  const edits = syncDocEdits(current, changed);
  const bindings = (profileIds?: string[]): PasswordBinding[] => {
    const doc = current();
    const s = useBrowser.getState();
    const withPasswords = { ...doc, types: { ...doc.types, passwords: true } };
    return Object.entries(doc.profiles)
      .filter(([id, link]) => (profileIds ? profileIds.includes(id) : link.enabled && !link.retire) && !!s.profiles[id] && typeSynced(withPasswords, "passwords", id))
      .map(([id, link]) => ({ profile: engineProfile(s, id), scope: profileScope(link.syncId) }));
  };

  const revoke = async (native: Native, revoked: PasswordBinding[]) => {
    const consent = consentToken();
    for (const binding of revoked) {
      await answered(() => native.revokePasswordSync(binding.profile, binding.scope)).catch((error: unknown) =>
        warnFor(consent, "[sync] couldn't turn off password sync for a profile", error),
      );
    }
  };

  return {
    ...edits,
    async passwordConsentMissing(native: Native): Promise<boolean> {
      const doc = current();
      if (!doc.enabled || !doc.types.passwords) return false;
      for (const binding of bindings()) {
        const granted = await answered(() => native.passwordSyncConsent(binding.profile, binding.scope)).then((answer) => answer === true, () => null);
        if (granted === false) return true;
      }
      return false;
    },

    async setTypeSynced(type: DataType, enabled: boolean): Promise<void> {
      const native = SyncNative;
      if (type !== "passwords" || !native) return edits.setTypeSynced(type, enabled);
      if (!enabled) {
        const revoked = bindings();
        edits.setTypeSynced(type, false);
        await revoke(native, revoked);
        return publish({ passwordsNeedConsent: false });
      }
      for (const binding of bindings()) {
        const granted = await answered(() => native.grantPasswordSync(binding.profile, binding.scope)).catch(() => false);
        if (granted !== true) return publish({ passwordsNeedConsent: true });
      }
      forcePasswords();
      edits.setTypeSynced(type, true);
      publish({ passwordsNeedConsent: false });
    },

    setProfileSynced(profileId: string, enabled: boolean): void {
      const native = SyncNative;
      const revoked = enabled || !native ? [] : bindings([profileId]);
      edits.setProfileSynced(profileId, enabled);
      if (native && revoked.length) void revoke(native, revoked);
    },
  };
}
