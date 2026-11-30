import { asSecret, type Secret } from "@ardia/core";
import { SyncNative } from "../../platform/sync";

export type { FolderInfo } from "../../platform/sync";

type RecoveryPhrase = Secret<"syncPhrase">;

export type RecoverySession = number;

export const recoverySession = (): RecoverySession => {
  try {
    return SyncNative?.recoveryDisclosureSession?.() ?? 0;
  } catch {
    return 0;
  }
};

export async function recoveryWords(session: RecoverySession): Promise<RecoveryPhrase | null> {
  const words = await SyncNative?.recoveryWords(session);
  return words?.length ? asSecret("syncPhrase", words.join(" ")) : null;
}

let codeCounts = { sync_codes_shown: 0, sync_codes_declined: 0 };

export async function recoveryQrCode(session: RecoverySession): Promise<string | null> {
  const code = (await SyncNative?.qrCode(session).catch(() => null)) ?? null;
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
export const saveRecoveryKit = (format: "pdf" | "text", session: RecoverySession) => SyncNative?.saveRecoveryKit(format, session);
export const copyRecoveryKit = (session: RecoverySession) => SyncNative?.copyRecoveryKit(session);
export const shareRecoveryKit = (session: RecoverySession) => SyncNative?.shareRecoveryKit(session);
export const copyRecoveryPhrase = (session: RecoverySession) => SyncNative?.copyRecoveryPhrase(session);
export const revealSyncFolder = (path: string) => SyncNative?.revealFolder(path);

export type RecoveryRevocation = "dismissed" | "locked" | "slept" | "keyChanged";

export const STALE_RECOVERY_ANSWER: unique symbol = Symbol("stale recovery answer");
export type StaleRecoveryAnswer = typeof STALE_RECOVERY_ANSWER;

type DisclosureIo = {
  session: () => RecoverySession;
  revoke: () => void;
  onRevoked: (listener: (reason: RecoveryRevocation) => void) => { remove(): void };
};

const nativeDisclosure: DisclosureIo = {
  session: recoverySession,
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
  guard<T>(start: (session: RecoverySession) => Promise<T> | T | undefined): Promise<T | null | StaleRecoveryAnswer>;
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
    async guard<T>(start: (session: RecoverySession) => Promise<T> | T | undefined) {
      if (!open) return STALE_RECOVERY_ANSWER;
      const started = generation;
      let value: T | undefined;
      try {
        value = await start(io.session());
      } catch {
        value = undefined;
      }
      if (!open || started !== generation) return STALE_RECOVERY_ANSWER;
      return value ?? null;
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
