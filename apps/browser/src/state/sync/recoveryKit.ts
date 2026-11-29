import { asSecret, type Secret } from "@ardia/core";
import { SyncNative } from "../../platform/sync";

export type { FolderInfo } from "../../platform/sync";

type RecoveryPhrase = Secret<"syncPhrase">;

export async function recoveryWords(): Promise<RecoveryPhrase | null> {
  const words = await SyncNative?.recoveryWords();
  return words?.length ? asSecret("syncPhrase", words.join(" ")) : null;
}

let codeCounts = { sync_codes_shown: 0, sync_codes_declined: 0 };

export async function recoveryQrCode(): Promise<string | null> {
  const code = (await SyncNative?.qrCode().catch(() => null)) ?? null;
  if (code) codeCounts.sync_codes_shown++;
  else codeCounts.sync_codes_declined++;
  return code;
}

export function takeSyncCodeCounts() {
  const taken = codeCounts;
  codeCounts = { sync_codes_shown: 0, sync_codes_declined: 0 };
  return taken;
}

export const recoveryKitPreview = (width: number) => SyncNative?.recoveryKitPreview(width);
export const saveRecoveryKit = (format: "pdf" | "text") => SyncNative?.saveRecoveryKit(format);
export const copyRecoveryKit = () => SyncNative?.copyRecoveryKit();
export const shareRecoveryKit = () => SyncNative?.shareRecoveryKit();
export const copyRecoveryPhrase = () => SyncNative?.copyRecoveryPhrase();
export const revealSyncFolder = (path: string) => SyncNative?.revealFolder(path);

export type RecoveryRevocation = "dismissed" | "locked" | "slept" | "keyChanged";

type DisclosureIo = {
  revoke: () => void;
  onRevoked: (listener: (reason: RecoveryRevocation) => void) => { remove(): void };
};

const nativeDisclosure: DisclosureIo = {
  revoke: () => {
    try {
      SyncNative?.revokeRecoveryGrant?.();
    } catch {}
  },
  onRevoked: (listener) => {
    try {
      return SyncNative?.addListener?.("onRecoveryRevoked", (event) => listener(event?.reason ?? "locked")) ?? { remove() {} };
    } catch {
      return { remove() {} };
    }
  },
};

export type RecoveryDisclosure = {
  readonly open: boolean;
  guard<T>(pending: Promise<T> | T | undefined): Promise<T | null>;
  close(): void;
};

export function recoveryDisclosure(onRevoked: (reason: RecoveryRevocation) => void, io: DisclosureIo = nativeDisclosure): RecoveryDisclosure {
  let open = true;
  let generation = 0;
  const subscription = io.onRevoked((reason) => {
    if (!open) return;
    generation++;
    onRevoked(reason);
  });
  return {
    get open() {
      return open;
    },
    async guard<T>(pending: Promise<T> | T | undefined) {
      const started = generation;
      let value: T | undefined;
      try {
        value = await pending;
      } catch {
        return null;
      }
      return open && started === generation && value !== undefined ? value : null;
    },
    close() {
      if (!open) return;
      open = false;
      generation++;
      subscription.remove();
      io.revoke();
    },
  };
}
