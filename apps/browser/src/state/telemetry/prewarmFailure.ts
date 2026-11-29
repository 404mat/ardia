const PREWARM_FAILURES: Record<number, string> = {
  [-1]: "unfinished",
  [-2]: "spawn",
  [-3]: "rejected",
  [-4]: "no_disclaim",
  [-5]: "copy",
  [-6]: "stopped",
  [-7]: "signal",
  [-8]: "wrong_version",
};

const LEGACY_STOPPED = 9;

export type PrewarmRecord = { status?: number; v?: number };

export const prewarmFailure = (record: PrewarmRecord | null | undefined) => {
  const status = record?.status;
  if (status == null || status === 0) return null;
  if (status === LEGACY_STOPPED && record?.v == null) return "stopped";
  return PREWARM_FAILURES[status] ?? "exit";
};
