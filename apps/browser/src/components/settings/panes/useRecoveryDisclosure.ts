import { useCallback, useEffect, useRef } from "react";
import { recoveryDisclosure, STALE_RECOVERY_ANSWER, type RecoveryDisclosure, type RecoverySession, type StaleRecoveryAnswer } from "../../../state/sync/recoveryKit";

export function useRecoveryDisclosure(onRevoked: () => void) {
  const revoked = useRef(onRevoked);
  revoked.current = onRevoked;
  const current = useRef<RecoveryDisclosure | null>(null);
  useEffect(() => {
    const opened = recoveryDisclosure(() => revoked.current());
    current.current = opened;
    return () => {
      if (current.current === opened) current.current = null;
      opened.close();
    };
  }, []);
  return useCallback(<T,>(start: (session: RecoverySession) => Promise<T> | T | undefined): Promise<T | null | StaleRecoveryAnswer> => {
    const disclosure = current.current;
    return disclosure?.open ? disclosure.guard(start) : Promise.resolve(STALE_RECOVERY_ANSWER);
  }, []);
}
