const PREWARM_FAILURES: Record<number, string> = { [-1]: "unfinished", [-2]: "spawn", [-3]: "rejected", [-4]: "no_disclaim", [-5]: "copy", 9: "stopped" };

export const prewarmFailure = (status: number | undefined) => (status == null || status === 0 ? null : (PREWARM_FAILURES[status] ?? "exit"));
